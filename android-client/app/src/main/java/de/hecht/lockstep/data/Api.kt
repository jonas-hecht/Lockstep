package de.hecht.lockstep.data

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONObject
import java.io.IOException
import java.net.URLEncoder
import java.util.concurrent.TimeUnit

data class RemoteFile(
    val name: String,
    val sha256: String?,
    val size: Long,
    val deleted: Boolean,
    val createdAt: Long,
    val modifiedAt: Long,
    val modifiedBy: String,
    val versionId: Long,
    val versionCount: Long,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("name", name)
        .put("sha256", sha256 ?: JSONObject.NULL)
        .put("size", size)
        .put("deleted", deleted)
        .put("createdAt", createdAt)
        .put("modifiedAt", modifiedAt)
        .put("modifiedBy", modifiedBy)
        .put("versionId", versionId)
        .put("versionCount", versionCount)

    companion object {
        fun from(o: JSONObject) = RemoteFile(
            name = o.getString("name"),
            sha256 = if (o.isNull("sha256")) null else o.getString("sha256"),
            size = o.getLong("size"),
            deleted = o.getBoolean("deleted"),
            createdAt = o.getLong("createdAt"),
            modifiedAt = o.getLong("modifiedAt"),
            modifiedBy = o.getString("modifiedBy"),
            versionId = o.getLong("versionId"),
            versionCount = o.getLong("versionCount"),
        )
    }
}

data class Version(val id: Long, val sha256: String?, val size: Long, val deleted: Boolean, val createdAt: Long, val deviceName: String)

/** Set by the app: true while Android blocks access to the local network for us (Android 17+). */
@Volatile
var localNetworkBlocked: () -> Boolean = { false }

sealed class ApiException(message: String) : IOException(message) {
    class Unauthorized(message: String) : ApiException(message)
    class Conflict : ApiException("Changed on the server in the meantime")
    class Rejected(message: String) : ApiException(message)
    class NotFound : ApiException("Not found on the server")
    class Network(message: String) : ApiException(message)
}

/** Blocking client for the Lockstep server API (docs/protocol.md). Call from background threads only. */
class Api(serverUrl: String, private val token: String?) {
    private val base = serverUrl.trimEnd('/')
    private val client = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(60, TimeUnit.SECONDS)
        .callTimeout(2, TimeUnit.MINUTES)
        .build()

    private fun enc(name: String) = URLEncoder.encode(name, "UTF-8").replace("+", "%20")

    private fun req(path: String) = Request.Builder().url("$base/api/$path").apply {
        token?.let { header("Authorization", "Bearer $it") }
    }

    private fun <T> call(request: Request, handle: (Response) -> T): T {
        val response = try {
            client.newCall(request).execute()
        } catch (e: IOException) {
            if (localNetworkBlocked()) {
                throw ApiException.Network(
                    "Lockstep is not allowed to access the local network. " +
                        "Allow it in Android settings: Apps → Lockstep → Permissions → Nearby devices.",
                )
            }
            throw ApiException.Network("Cannot reach server: ${e.message ?: e.javaClass.simpleName}")
        }
        response.use {
            if (it.isSuccessful) return handle(it)
            val body = runCatching { it.body.string() }.getOrDefault("")
            val msg = runCatching { JSONObject(body).getString("message") }.getOrDefault("HTTP ${it.code}")
            throw when (it.code) {
                401 -> ApiException.Unauthorized(msg)
                404 -> ApiException.NotFound()
                409 -> ApiException.Conflict()
                413, 422 -> ApiException.Rejected(msg)
                else -> ApiException.Network("Server error: $msg")
            }
        }
    }

    private fun json(r: Response) = JSONObject(r.body.string())

    fun login(password: String, deviceName: String): String {
        val body = JSONObject().put("password", password).put("deviceName", deviceName).toString()
            .toRequestBody("application/json".toMediaType())
        return call(req("login").post(body).build()) { json(it).getString("token") }
    }

    fun logout() {
        call(req("logout").post(ByteArray(0).toRequestBody()).build()) { }
    }

    fun list(): List<RemoteFile> = call(req("files").get().build()) { r ->
        val arr = json(r).getJSONArray("files")
        List(arr.length()) { RemoteFile.from(arr.getJSONObject(it)) }
    }

    private fun fetchVerified(path: String, expected: String?): ByteArray = call(req(path).get().build()) { r ->
        val claimed = r.header("X-Content-SHA256")?.lowercase() ?: throw ApiException.Network("Server sent no content hash")
        val data = r.body.bytes()
        val actual = sha256Hex(data)
        if (actual != claimed || (expected != null && expected != actual)) {
            throw ApiException.Network("Downloaded content does not match its hash (transfer corrupted)")
        }
        data
    }

    /** Downloads head content, verified against the server's hash and [expected]. */
    fun download(name: String, expected: String?): ByteArray = fetchVerified("files/${enc(name)}", expected)

    /** Uploads; [base] = null creates the file (If-None-Match: *). */
    fun upload(name: String, data: ByteArray, base: String?): RemoteFile {
        val b = req("files/${enc(name)}")
            .header("X-Content-SHA256", sha256Hex(data))
            .apply { if (base != null) header("If-Match", "\"$base\"") else header("If-None-Match", "*") }
            .put(data.toRequestBody("application/octet-stream".toMediaType()))
            .build()
        return call(b) { RemoteFile.from(json(it)) }
    }

    fun delete(name: String, base: String) {
        call(req("files/${enc(name)}").header("If-Match", "\"$base\"").delete().build()) { }
    }

    fun versions(name: String): List<Version> = call(req("files/${enc(name)}/versions").get().build()) { r ->
        val arr = json(r).getJSONArray("versions")
        List(arr.length()) {
            val o = arr.getJSONObject(it)
            Version(
                o.getLong("id"), if (o.isNull("sha256")) null else o.getString("sha256"), o.getLong("size"),
                o.getBoolean("deleted"), o.getLong("createdAt"), o.getString("deviceName"),
            )
        }
    }

    fun restore(name: String, id: Long): RemoteFile =
        call(req("files/${enc(name)}/versions/$id/restore").post(ByteArray(0).toRequestBody()).build()) { RemoteFile.from(json(it)) }
}
