package de.hecht.lockstep.data

/** The sync decision table, see docs/protocol.md "Sync algorithm". */
enum class Action { IN_SYNC, DOWNLOAD, DELETE_LOCAL, UPLOAD, CREATE, DELETE_REMOTE, CONFLICT }

fun decide(base: String?, local: String?, remote: String?): Action {
    if (local == remote) return Action.IN_SYNC
    if (local == base) return if (remote == null) Action.DELETE_LOCAL else Action.DOWNLOAD
    if (remote == base) {
        return when {
            local == null -> Action.DELETE_REMOTE
            base == null -> Action.CREATE
            else -> Action.UPLOAD
        }
    }
    return when {
        local == null -> Action.DOWNLOAD
        remote == null -> Action.CREATE
        else -> Action.CONFLICT
    }
}
