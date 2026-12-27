# syntax=docker/dockerfile:1
# torrential's engine for a server or NAS: the static Linux binary a release builds, on a small
# Debian. Debian brings the glibc that the ffmpeg torrential fetches needs. CA certificates come
# from a stage that runs on the build machine, so an image for another architecture builds without
# emulating it.
#
# The release job puts each architecture's binary in image/<amd64|arm64>/torrential. By hand, on
# Linux:
#   scripts/release.sh
#   mkdir -p image/amd64 && tar -xzf dist/torrential-x86_64-unknown-linux-musl.tar.gz -C image/amd64
#   docker build -t torrential .
#
# Run it on the host's network, since finding TVs (SSDP) multicasts on the home network.
# Everything it keeps is in /data. Then make the admin account, the first one:
#   mkdir -p ~/torrential
#   docker run -d --name torrential --network host --user "$(id -u):$(id -g)" \
#     -v ~/torrential:/data ghcr.io/nexxeln/torrential
#   docker exec -it torrential torrential users add <name> --admin
# To have Cloudflare Turnstile check sign-ins from the network, add both of its keys to docker run:
#   -e TORRENTIAL_TURNSTILE_SITE_KEY=… -e TORRENTIAL_TURNSTILE_SECRET_KEY=…
#
# To upgrade, pull the new image and recreate the container on the same /data. As it starts, the
# engine copies its database to /data/state/state.v<N>.bak, then migrates it. To roll back, run the
# older image. If it says the database is from a newer torrential, stop the container, replace
# /data/state/state.db with that copy, delete state.db-wal and state.db-shm if they are there, and
# start it again.

FROM --platform=$BUILDPLATFORM debian:13-slim AS build
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && mkdir -p /out/data

FROM debian:13-slim
ARG TARGETARCH
# The repository and image name this build is published under.
ARG SOURCE=https://github.com/nexxeln/torrential
ARG IMAGE=ghcr.io/nexxeln/torrential
LABEL org.opencontainers.image.source="${SOURCE}" \
      org.opencontainers.image.description="Search for a film or show, press Play, and watch it while it downloads." \
      org.opencontainers.image.licenses="MIT"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build --chown=1000:1000 /out/data /data
COPY --chmod=755 image/${TARGETARCH}/torrential /usr/local/bin/torrential
COPY image/${TARGETARCH}/LICENSE image/${TARGETARCH}/THIRD-PARTY-LICENSES /usr/share/doc/torrential/
# Config in /data/config, downloads in /data/Downloads/torrential.
# Without a UTF-8 LANG, libtorrent writes each character outside ASCII in a file name as a dot.
ENV HOME=/data TORRENTIAL_HOME=/data TORRENTIAL_IMAGE=${IMAGE} LANG=C.UTF-8
USER 1000:1000
WORKDIR /data
VOLUME /data
EXPOSE 47919
ENTRYPOINT ["torrential"]
CMD ["engine", "run", "--server"]
