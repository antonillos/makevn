#!/usr/bin/env bash

makevn_collect_compose_args() {
  python3 "$(dirname "${BASH_SOURCE[0]}")/compose_args.py" "${3:-${PWD}}" "$1" "$2"
}
