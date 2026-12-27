FROM node:26-alpine
ENV NODE_ENV=production \
    LOCKSTEP_DATA_DIR=/data \
    PORT=8080
WORKDIR /app
# No runtime dependencies: Node runs the TypeScript sources directly.
COPY package.json ./
COPY src ./src
COPY web ./web
RUN mkdir -p /data && chown node:node /data
USER node
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s \
  CMD wget -qO- http://127.0.0.1:8080/api/health || exit 1
CMD ["node", "src/main.ts"]
