FROM lukemathwalker/cargo-chef:latest-rust-1.88.0 AS chef
RUN apt update \
    && apt install -y git libssl-dev pkg-config\
    && apt clean \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app

#
# Cache dependencies
#

FROM chef AS planner
# cargo-chef needs every workspace member, so copy the whole tree (.dockerignore applies)
COPY . .
RUN cargo chef prepare --bin differential_fuzzer --recipe-path recipe.json

#
# Build the project.
#

FROM chef AS builder

COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --bin differential_fuzzer --recipe-path recipe.json
COPY . .

RUN cargo build --bin differential_fuzzer

#
# The final image.
#

FROM debian:bookworm-slim AS runtime
# Install Bun (we want to use a fancy shell so we can e.g. post github issues when simulator fails)
RUN apt-get update && apt-get install -y \
    curl \
    unzip \
    ca-certificates \
    libssl3 \
    openssl \
    && curl -fsSL https://bun.sh/install | bash \
    && ln -s /root/.bun/bin/bun /usr/local/bin/bun \
    && rm -rf /var/lib/apt/lists/*

# Accept git hash as build argument
ARG GIT_HASH
ENV GIT_HASH=${GIT_HASH:-unknown}

WORKDIR /app
COPY --from=builder /app/target/debug/differential_fuzzer /app/differential_fuzzer
COPY testing/differential-oracle/fuzzer/docker-runner/package.json testing/differential-oracle/fuzzer/docker-runner/tsconfig.json ./
RUN bun install
COPY testing/differential-oracle/fuzzer/docker-runner/*.ts ./

RUN chmod +x /app/docker-entrypoint.fuzzer.ts
RUN chmod +x /app/differential_fuzzer

ENTRYPOINT ["bun", "/app/docker-entrypoint.fuzzer.ts"]
# Arguments can be passed at runtime
CMD []
