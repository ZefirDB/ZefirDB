#!/usr/bin/env bash

exec /bin/zefirdb_stress --fts --nr-threads 2 --nr-iterations 10000 --tx-mode concurrent "$@"
