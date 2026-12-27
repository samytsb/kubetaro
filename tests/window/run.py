#!/usr/bin/env python3
"""tests/window/run.py <the app> <folder> <kubeconfig> <context> <scenario>...

Opens the app on a cluster and plays the scenarios, one after the other. The folder gets the
pictures, what the pages said, the output of the app and report.md. Exit code 1: a step failed.
Only for a runner of GitHub Actions: tests/window/run.sh prepares its screen.
"""

import importlib
import sys

from cluster import Cluster
from window import start_app


def main():
    program, out, kubeconfig, context, *scenarios = sys.argv[1:]
    cluster = Cluster(kubeconfig, context)
    window = start_app(
        program, out, "--kubeconfig", kubeconfig, "--context", context,
        "--lang", "fr", "--window-bounds", "0,0,1440,900",
    )
    try:
        window.ready()
        for name in scenarios:
            print(f"--- {name}", flush=True)
            importlib.import_module(name).play(window, cluster)
    finally:
        failed = window.report()
        if window.app.poll() is None:
            window.app.terminate()
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
