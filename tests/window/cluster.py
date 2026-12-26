"""The throwaway cluster of the runner: what a scenario prepares, and what the cluster became.

A step does something in the window; this module says whether the cluster agrees. It only talks to
the cluster of tests/kind/it.sh, with the kubeconfig that the run gives.
"""

import json
import pathlib
import re
import subprocess
import time

from window import Failed

KIND = pathlib.Path(__file__).resolve().parent.parent / "kind"
# The image of the Pods of a scenario: the one that `tools.sh image` pulls in the node.
BUSYBOX = re.search(r"^BUSYBOX_IMAGE=(\S+)", (KIND / "tools.env").read_text(), re.M).group(1)


class Cluster:
    def __init__(self, kubeconfig, context):
        self.kubeconfig, self.context = kubeconfig, context

    def kubectl(self, *arguments, text=None, check=True):
        """What kubectl prints. `text` goes to its standard input."""
        done = subprocess.run(
            ["kubectl", "--kubeconfig", self.kubeconfig, "--context", self.context, *arguments],
            input=text, capture_output=True, text=True, check=False, timeout=180,
        )
        if check and done.returncode != 0:
            raise Failed(f"kubectl {' '.join(arguments)}: {done.stderr.strip()[-600:]}")
        return done.stdout

    def apply(self, text, namespace=None):
        """Applies `text`, the YAML of one object or more. The namespace is made if it is not there."""
        if namespace:
            self.kubectl("create", "namespace", namespace, check=False)
        inside = ("-n", namespace) if namespace else ()
        self.kubectl(*inside, "apply", "-f", "-", text=text)

    def get(self, kind, name, namespace=None):
        """The object as the API server gives it, or None."""
        inside = ("-n", namespace) if namespace else ()
        text = self.kubectl(*inside, "get", kind, name, "-o", "json", "--ignore-not-found")
        return json.loads(text) if text.strip() else None

    def wait(self, what, look, timeout=90):
        """Waits until `look()` is true, and gives it back."""
        end = time.time() + timeout
        while True:
            found = look()
            if found:
                return found
            if time.time() > end:
                raise Failed(f"the cluster, after {timeout:.0f} s: {what}")
            time.sleep(1)

    def ready(self, kind, name, namespace, timeout=120):
        """Waits until a workload runs all its Pods."""
        self.kubectl("-n", namespace, "rollout", "status", f"{kind}/{name}", f"--timeout={timeout}s")
