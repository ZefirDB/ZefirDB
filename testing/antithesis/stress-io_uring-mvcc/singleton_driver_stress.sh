#!/usr/bin/env bash

/bin/zefirdb_stress --nr-threads 2 --nr-iterations 10000 --vfs io_uring --tx-mode concurrent
