# Built from the root of the repository: docker build --file apps/docs/Dockerfile .
# The site runs the real database in the page, so its build needs the crate as WebAssembly.
FROM rust:1-slim AS build
WORKDIR /app
# Before the code, so that changing it doesn't compile this again. The version must match Cargo.lock.
RUN rustup target add wasm32-unknown-unknown \
  && cargo install wasm-bindgen-cli --version 0.2.131 --root target/tools --locked
COPY --from=oven/bun:1.5.0-slim /usr/local/bin/bun /usr/local/bin/bun
# Astro runs on Node, in the version that .node-version names.
COPY --from=node:26.15.1-slim /usr/local/bin/node /usr/local/bin/node
COPY . .
# The only install script sets up git hooks, and the image has no git.
RUN bun ci --ignore-scripts
RUN bun run --filter @byearlybird/starling-db build && bun run --filter docs build

FROM oven/bun:1.5.0-slim
WORKDIR /app
COPY apps/docs/server.ts .
COPY --from=build /app/apps/docs/dist dist
ENV NODE_ENV=production
CMD ["bun", "server.ts"]
