#!/bin/sh
set -eu
export GOENV=off GOTOOLCHAIN=local GOPROXY=off GOWORK=off CGO_ENABLED=0
export GOOS=linux GOARCH=arm64 GOARM64=v8.0 GOMAXPROCS=2
export GOFLAGS= GOEXPERIMENT= GODEBUG= LC_ALL=C
test "$(go env GOVERSION)" = go1.27.4
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
export GOCACHE="$work/cache" GOPATH="$work/home"
digest() {
    if command -v sha256sum >/dev/null; then
        sha256sum "$1"
    else
        shasum -a 256 "$1"
    fi
}
go list -deps cmd/gofmt > list
sort list > deps
go build -trimpath -buildvcs=false -o normal cmd/gofmt
go build -trimpath -buildvcs=false -ldflags=-buildid=control -o changed cmd/gofmt
if [ "$(go env GOHOSTOS)" = linux ]; then
    test "$(printf 'package main\n' | ./normal)" = 'package main'
fi
a=$(digest deps)
b=$(digest normal)
c=$(digest changed)
test "${b%% *}" != "${c%% *}"
printf 'TARGET %s %s %s\n' "${a%% *}" "${b%% *}" "${c%% *}"
