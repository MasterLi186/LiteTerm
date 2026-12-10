# 极简 scratch 镜像（仅包含 musl 全静态二进制，总镜像体积约 4 MB）
FROM scratch
COPY liteterm-relay /liteterm-relay
EXPOSE 19530
ENTRYPOINT ["/liteterm-relay"]
