# syntax=docker/dockerfile:1
FROM rust:1.89-bookworm AS source
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY build.rs ./
COPY proto ./proto
COPY src ./src
COPY site/assets/theme.css ./site/assets/theme.css
COPY site/assets/fonts ./site/assets/fonts
COPY site/assets/vendor/three ./site/assets/vendor/three
COPY tests ./tests
COPY examples ./examples
COPY benchmarks/ha_reader_apply.rs ./benchmarks/ha_reader_apply.rs
COPY benchmarks/ha_reader_apply_tests.rs ./benchmarks/ha_reader_apply_tests.rs
COPY benchmarks/ha_reader_strategies.rs ./benchmarks/ha_reader_strategies.rs
COPY benchmarks/ha_reader_resource.rs ./benchmarks/ha_reader_resource.rs
COPY benchmarks/ha_reader_resource_tests.rs ./benchmarks/ha_reader_resource_tests.rs
COPY benchmarks/ha_meas002.rs ./benchmarks/ha_meas002.rs
COPY benchmarks/ha_meas004.rs ./benchmarks/ha_meas004.rs
COPY benchmarks/ha_meas005.rs ./benchmarks/ha_meas005.rs
COPY benchmarks/ha_gateway_support.rs ./benchmarks/ha_gateway_support.rs
COPY bindings/c ./bindings/c
COPY crates ./crates
COPY deploy/azure-container-apps/ha/meas006-collect.sh ./deploy/azure-container-apps/ha/meas006-collect.sh
# The lib tests embed the DD-009 S8 C4 vectors with include_bytes! and the DD-009 decision 41 W6 golden request vectors
# with include_str!. Both test-running stages need them: test, and build under its VLITE_IMAGE_TESTS=1 default. (The S8
# image build of the api target sets VLITE_IMAGE_TESTS=0 and VLITE_IMAGE_BINS=shipped, decision 20(b) as amended.)
COPY docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors ./docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors
COPY docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values-vectors.txt ./docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values-vectors.txt

FROM source AS test
ARG TARGETARCH
# Leave room to import the test image alongside BuildKit's cached test binaries.
ENV CARGO_PROFILE_DEV_DEBUG=line-tables-only \
    CARGO_PROFILE_TEST_DEBUG=line-tables-only \
    CARGO_INCREMENTAL=0
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/app/target/debug,sharing=locked \
    case "$TARGETARCH" in \
      amd64) nextest_arch=x86_64; nextest_sha=32d1d8c0567b7a80bee2bad8bb09125c846da96bc009b2de11ec08557290c770 ;; \
      arm64) nextest_arch=aarch64; nextest_sha=6f82e375187cf3a1f3e336879a51940c315a5d0ce7253f7e517ad28295b74189 ;; \
      *) echo "Unsupported Nextest build architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac \
    && curl -fsSL "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.149/cargo-nextest-0.9.149-${nextest_arch}-unknown-linux-gnu.tar.gz" -o /tmp/cargo-nextest.tar.gz \
    && echo "$nextest_sha  /tmp/cargo-nextest.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/cargo-nextest.tar.gz -C /usr/local/bin cargo-nextest \
    && rm /tmp/cargo-nextest.tar.gz \
    && cargo nextest run --locked --workspace --all-targets --all-features --test-threads 2
# The build fails if any test fails; running this image does not repeat the suite.
CMD ["true"]

FROM source AS build
# Release image publishing sets VLITE_IMAGE_TESTS=0 because the same suite has
# already passed natively on each published architecture, and
# VLITE_IMAGE_BINS=shipped to build only the binaries the runtime and api
# images copy (same features, no vlite-ffi). The default "all" builds every
# binary plus the graph-enabled C library.
ARG VLITE_IMAGE_TESTS=1
ARG VLITE_IMAGE_BINS=all
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/app/target/debug,sharing=locked \
    --mount=type=cache,target=/app/target/release,sharing=locked \
    if [ "$VLITE_IMAGE_TESTS" = "1" ]; then cargo test --locked --workspace --all-targets --all-features; \
       elif [ "$VLITE_IMAGE_TESTS" != "0" ]; then echo "VLITE_IMAGE_TESTS must be 0 or 1" >&2; exit 1; fi \
    && case "$VLITE_IMAGE_BINS" in \
         all) shipped="" ;; \
         shipped) shipped="--bin vlite-smoke --bin vlite-maintain --bin vlite-bench --bin vlite-server --bin vlite-ready-probe" ;; \
         *) echo "VLITE_IMAGE_BINS must be all or shipped" >&2; exit 1 ;; \
       esac \
    && cargo build --locked --release ${shipped:---bins} --features http-embedder,otel,tools,import-formats,json,mcp,server,grpc,gpu,mcp-proxy \
    && if [ "$VLITE_IMAGE_BINS" = "all" ]; then cargo build --locked --release -p vlite-ffi; fi \
    && mkdir /out \
    && cp target/release/vlite-smoke target/release/vlite-maintain target/release/vlite-bench target/release/vlite-server target/release/vlite-ready-probe /out/

FROM debian:bookworm-slim AS runtime
RUN groupadd --gid 10001 vlite \
    && useradd --uid 10001 --gid vlite --no-create-home --shell /usr/sbin/nologin vlite \
    && mkdir /data \
    && mkdir /admin \
    && chown vlite:vlite /data /admin \
    && chmod 700 /admin
COPY --from=build /out/vlite-smoke /usr/local/bin/vlite-smoke
COPY --from=build /out/vlite-maintain /usr/local/bin/vlite-maintain
COPY --from=build /out/vlite-bench /usr/local/bin/vlite-bench
COPY --from=build /out/vlite-server /usr/local/bin/vlite-server
COPY --from=build /out/vlite-ready-probe /usr/local/bin/vlite-ready-probe
USER 10001:10001
WORKDIR /data
ENTRYPOINT ["/usr/local/bin/vlite-smoke"]
CMD ["run", "/data/smoke.vlite"]

FROM runtime AS api
ENTRYPOINT ["/usr/local/bin/vlite-server"]
CMD ["/data/vectors.vlite", "--create-if-missing", "3", "--bind", "0.0.0.0:8080", "--allow-remote"]

FROM api AS cutover-measure
USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3 \
    && rm -rf /var/lib/apt/lists/*
COPY deploy/azure-container-apps/ha/standalone-fixture/observe_process.py /usr/local/bin/observe_process.py
USER 10001:10001

FROM cutover-measure AS cutover-collector
COPY --from=source /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
ENV SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
COPY deploy/azure-container-apps/ha/standalone-fixture/local-topology.py \
     deploy/azure-container-apps/ha/standalone-fixture/causal_window.py \
     deploy/azure-container-apps/ha/standalone-fixture/collector_clock.py \
     deploy/azure-container-apps/ha/standalone-fixture/reader_visibility.py /usr/local/bin/
RUN /usr/bin/python3 -I -B -c "import ssl, sys; sys.path.insert(0, '/usr/local/bin'); import causal_window, collector_clock, reader_visibility; assert ssl.create_default_context().cert_store_stats()['x509_ca'] > 0"
ENTRYPOINT ["/usr/bin/python3", "-I", "-B"]
CMD ["/run/vlite-collector/collect.py"]

FROM source AS gateway-measure-build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/gateway-measure-target,sharing=locked \
    cargo build --locked --target-dir /gateway-measure-target --release --features server --bin vlite-server --example ha-meas004 --example ha-meas005 \
    && mkdir /out \
    && cp /gateway-measure-target/release/vlite-server /gateway-measure-target/release/examples/ha-meas004 /gateway-measure-target/release/examples/ha-meas005 /out/

FROM debian:bookworm-slim AS gateway-measure
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 vlite \
    && useradd --uid 10001 --gid vlite --no-create-home --shell /usr/sbin/nologin vlite \
    && mkdir /measurement \
    && chown vlite:vlite /measurement \
    && chmod 700 /measurement
COPY --from=gateway-measure-build /out/vlite-server /usr/local/bin/vlite-server
COPY --from=gateway-measure-build /out/ha-meas004 /usr/local/bin/ha-meas004
COPY --from=gateway-measure-build /out/ha-meas005 /usr/local/bin/ha-meas005
COPY deploy/azure-container-apps/ha/measure-gateway-entrypoint.py /usr/local/bin/measure-gateway-entrypoint.py
USER 10001:10001
WORKDIR /measurement
ENTRYPOINT ["/usr/local/bin/vlite-server"]
CMD ["gateway-measure"]

FROM nginxinc/nginx-unprivileged:1.30.6-alpine AS dashboard
COPY deploy/dashboard.conf /etc/nginx/conf.d/default.conf
COPY src/dashboard/ /usr/share/nginx/html/
COPY site/assets/theme.css /usr/share/nginx/html/theme.css
COPY site/assets/fonts /usr/share/nginx/html/fonts
COPY site/assets/vendor/three/three.min.js /usr/share/nginx/html/three.min.js
COPY site/assets/vendor/three/LICENSE /usr/share/nginx/html/three.LICENSE
USER root
RUN sed -i \
    -e 's|name="vlite-api-base" content=""|name="vlite-api-base" content="/api"|' \
    -e 's|href="/dashboard/style.css"|href="/style.css"|' \
    -e 's|href="/dashboard/graph.css"|href="/graph.css"|' \
    -e 's|src="/dashboard/app.js"|src="/app.js"|' \
    -e 's|src="/dashboard/console-tools.js"|src="/console-tools.js"|' \
    -e 's|src="/dashboard/tenant-deployments.js"|src="/tenant-deployments.js"|' \
    -e 's|src="/dashboard/admin-tools.js"|src="/admin-tools.js"|' \
    -e 's|src="/dashboard/observability.js"|src="/observability.js"|' \
    -e 's|src="/dashboard/navigation.js"|src="/navigation.js"|' \
    -e 's|src="/dashboard/graph.js"|src="/graph.js"|' \
    -e 's|src="/dashboard/ambience.js"|src="/ambience.js"|' \
    /usr/share/nginx/html/index.html
USER 101
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD wget -q -O /dev/null http://127.0.0.1:8080/ || exit 1
