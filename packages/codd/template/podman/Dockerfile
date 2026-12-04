# {{#zh}}备份、恢复、演练工具镜像: 以 MongoDB 镜像为底 (自带 mongodump, mongorestore, mongosh 及其全部依赖库),{{/zh}}{{#en}}Operations tools image (backup, restore, drill): based on the MongoDB image (includes mongodump, mongorestore, mongosh),{{/en}}
# {{#zh}}再把 Bun 二进制从官方 Bun 镜像拷进来运行 TypeScript。{{/zh}}{{#en}}with the Bun binary copied from the official Bun image to execute TypeScript scripts.{{/en}}
# {{#zh}}镜像坐标全部由 podman-compose.yml 从 .env 传入, 本文件不硬编码版本号。{{/zh}}{{#en}}All image coordinates are injected by podman-compose.yml from .env; no versions are hardcoded here.{{/en}}
ARG BUN_IMAGE=oven/bun:1.4.5-slim
ARG MONGO_IMAGE=mongo:latest

FROM ${BUN_IMAGE} AS bun

FROM ${MONGO_IMAGE}
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
# {{#zh}}mongo 镜像默认入口会启动 mongod, 这里清空, 由 compose 或 podman run 指定命令{{/zh}}{{#en}}Clear default mongo entrypoint (mongod) so compose or podman run specifies the command{{/en}}
ENTRYPOINT []

WORKDIR /app
COPY package.json bun.lock bunfig.toml ./
RUN bun install --production --frozen-lockfile
COPY backup.ts drill.ts lib.ts restore.ts ./
