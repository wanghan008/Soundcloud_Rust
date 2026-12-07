FROM golang:1.25-alpine AS build
WORKDIR /src
COPY go.mod ./
COPY . .
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/motly-auth-api ./cmd/server

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /out/motly-auth-api /motly-auth-api
# Keep the Go heap small for 256 MB free-tier machines.
ENV PORT=8080 GOMEMLIMIT=48MiB
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/motly-auth-api"]
