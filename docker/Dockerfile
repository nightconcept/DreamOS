# The Dream image: a static musl `dream` on pinned Alpine, run as a non-root user.
# Build from the repo root: `just docker` (docker build -f docker/Dockerfile -t dream:dev .).
# cargo-chef keeps the dependency build in its own layer, so a source change
# rebuilds only the workspace crates.

FROM rust:1.100.1-alpine AS chef
# wasm32: crates/dream/build.rs builds the built-in kernel.wasm and shell.wasm.
RUN apk add --no-cache musl-dev \
    && rustup target add wasm32-unknown-unknown \
    && cargo install cargo-chef --locked --version 0.1.78
# Strip symbols to keep the image small. Set here so `cook` and `build` share it.
ENV CARGO_PROFILE_RELEASE_STRIP=symbols
WORKDIR /src

FROM chef AS plan
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
COPY --from=plan /src/recipe.json recipe.json
RUN cargo chef cook --release --locked --package dream --recipe-path recipe.json
COPY . .
# The build's commit (the context has no .git): `just docker` and CI pass them,
# and crates/dream/build.rs reads them for `dream --version`. Declared after
# `cook`, so a new commit does not rebuild the dependencies.
ARG DREAM_BUILD_SHA=""
ARG DREAM_BUILD_DATE=""
ENV DREAM_BUILD_SHA=${DREAM_BUILD_SHA} DREAM_BUILD_DATE=${DREAM_BUILD_DATE}
# musl targets link statically by default; fail the build if the binary is not.
RUN cargo build --release --locked --package dream \
    && ! (ldd target/release/dream 2>&1 | grep -q '=>') \
    && mkdir /out && cp target/release/dream /out/dream

FROM alpine:3.24.4
RUN addgroup -S -g 10001 dream \
    && adduser -S -D -H -u 10001 -G dream -s /sbin/nologin dream \
    && mkdir /data && chown dream:dream /data
COPY --from=build /out/dream /usr/local/bin/dream
ENV DREAM_HOME=/data
VOLUME /data
EXPOSE 7777
USER dream:dream
# dream shuts down cleanly (exit 0) on Ctrl-C, so `docker stop` sends SIGINT.
STOPSIGNAL SIGINT
HEALTHCHECK --interval=10s --timeout=3s --start-period=5s --retries=3 \
    CMD wget -q -O /dev/null "http://127.0.0.1:$(cat "$DREAM_HOME/port" 2>/dev/null || echo 7777)/" || exit 1
ENTRYPOINT ["dream"]
CMD ["up", "--host", "0.0.0.0", "--no-open"]
