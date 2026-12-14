#
# STAGE 1 - Build.
#
FROM rust:1.100.1-alpine3.25 AS builder

# Install build dependencies (C toolchain for aws-lc-sys)
RUN apk add --no-cache \
    musl-dev \
    gcc

# Set working directory
WORKDIR /app

# Copy dependency files
COPY Cargo.toml Cargo.lock ./
COPY rust-toolchain.toml ./

# Copy source code
COPY src ./src

# Build the application
RUN cargo build --release --locked



#
# STAGE 2 - Runtime.
#
FROM alpine:3.25

# Install runtime dependencies
RUN apk add --no-cache \
    ca-certificates \
    dumb-init

# Create non-root user
RUN addgroup -g 1000 nwr && \
    adduser -u 1000 -G nwr -s /bin/sh -D nwr

# Set working directory
WORKDIR /app

# Copy the binary from builder stage
COPY --from=builder /app/target/release/nats-webhook-relay /app/bin/nats-webhook-relay

# Change ownership
RUN chown -R nwr:nwr /app

# Switch to non-root user
USER nwr

# Set environment variables
ENV SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt

# Set entrypoint
ENTRYPOINT ["dumb-init", "--", "/app/bin/nats-webhook-relay"]

# Default command
CMD []
