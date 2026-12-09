#!/usr/bin/env python3
"""Exercise native process failover and WAL recovery using synthetic data.

This kills actual processes; it does not remove the OS page cache or simulate a
physical power failure. The modeled durability demo covers that separate model.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time


class CheckFailure(Exception):
    """A fixed-category integration failure with no captured process output."""


def hidden_options() -> dict:
    if os.name == "nt":
        return {"creationflags": subprocess.CREATE_NO_WINDOW}
    return {}


class Cluster:
    def __init__(self, binary: Path, directory: Path):
        self.binary = binary
        self.directory = directory
        self.processes: dict[int, subprocess.Popen] = {}
        sockets: list[socket.socket] = []
        try:
            for _ in range(3):
                reservation = socket.socket()
                reservation.bind(("127.0.0.1", 0))
                sockets.append(reservation)
            self.addresses = {
                node: f"127.0.0.1:{reservation.getsockname()[1]}"
                for node, reservation in enumerate(sockets, start=1)
            }
        finally:
            for reservation in sockets:
                reservation.close()

    def node_arguments(self, node: int, directory: Path | None = None) -> list[str]:
        arguments = [
            str(self.binary), "node", "--id", str(node),
            "--listen", self.addresses[node],
            "--data-dir", str(directory or self.directory / f"node-{node}"),
        ]
        for peer, address in self.addresses.items():
            arguments.extend(["--peer", f"{peer}={address}"])
        return arguments

    def start(self) -> None:
        for node in self.addresses:
            self.processes[node] = subprocess.Popen(
                self.node_arguments(node),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                **hidden_options(),
            )
        for node in self.addresses:
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                if self.processes[node].poll() is not None:
                    raise CheckFailure("node_start_failed")
                result = self.command(node, "status")
                if result and result.get("kind") == "status":
                    break
                time.sleep(0.05)
            else:
                raise CheckFailure("node_start_timeout")

    def command(self, node: int, command: str, *arguments: str) -> dict | None:
        try:
            result = subprocess.run(
                [str(self.binary), command, "--address", self.addresses[node], *arguments],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                timeout=8,
                check=False,
                **hidden_options(),
            )
            if result.returncode != 0 or len(result.stdout) > 16 * 1024:
                return None
            parsed = json.loads(result.stdout)
            return parsed if isinstance(parsed, dict) else None
        except (OSError, ValueError, subprocess.TimeoutExpired):
            return None

    def leader(self) -> int:
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            for node, process in self.processes.items():
                if process.poll() is not None:
                    continue
                status = self.command(node, "status")
                if not status or status.get("kind") != "status":
                    continue
                details = status.get("data", {})
                if details.get("leader") == node and details.get("state") == "Leader":
                    # A successful barrier read confirms the candidate can serve.
                    probe = self.command(node, "get", "__readiness__")
                    if probe and probe.get("kind") == "value":
                        return node
            time.sleep(0.1)
        raise CheckFailure("leader_election_timeout")

    def put(self, node: int, key: str, value: str) -> None:
        result = self.command(node, "put", key, value)
        if not result or result.get("kind") != "value":
            # Do not retry an unknown write and then count the retry as the
            # original acknowledgement. This test requires a definite response.
            raise CheckFailure("write_not_acknowledged")

    def expect(self, node: int, key: str, value: str) -> None:
        result = self.command(node, "get", key)
        if not result or result.get("kind") != "value":
            raise CheckFailure("read_unavailable")
        if result.get("data", {}).get("value") != value:
            raise CheckFailure("acknowledged_value_missing")

    def kill(self, node: int) -> None:
        process = self.processes[node]
        if process.poll() is None:
            process.kill()
        try:
            process.wait(timeout=8)
        except subprocess.TimeoutExpired as error:
            raise CheckFailure("node_kill_timeout") from error

    def close(self) -> None:
        for process in self.processes.values():
            if process.poll() is None:
                process.kill()
        for process in self.processes.values():
            try:
                process.wait(timeout=8)
            except subprocess.TimeoutExpired:
                # Continue cleanup of every other child even after one failure.
                pass

    def reject_changed_identity(self) -> None:
        directory = self.directory / "node-1"
        identity = directory / "node.json"
        before = hashlib.sha256(identity.read_bytes()).digest()
        try:
            result = subprocess.run(
                self.node_arguments(2, directory),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=8,
                check=False,
                **hidden_options(),
            )
        except subprocess.TimeoutExpired as error:
            raise CheckFailure("changed_identity_was_started") from error
        if result.returncode != 2:
            raise CheckFailure("changed_identity_not_rejected")
        if hashlib.sha256(identity.read_bytes()).digest() != before:
            raise CheckFailure("changed_identity_overwrote_record")


def run(binary: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="quorumlens-cli-") as temporary:
        cluster = Cluster(binary, Path(temporary))
        try:
            cluster.start()
            if cluster.command(1, "init") != {"kind": "ok"}:
                raise CheckFailure("cluster_initialization_failed")
            first_leader = cluster.leader()
            workload = Path(temporary) / "workload.json"
            recorded = Path(temporary) / "recorded-history.json"
            workload.write_text(json.dumps({"schema_version": 1, "phases": [
                [{"op": "put", "key": "recorded-cli", "value": "first"}],
                [{"op": "put", "key": "recorded-cli", "value": "second"},
                 {"op": "get", "key": "recorded-cli"}],
                [{"op": "get", "key": "recorded-cli"}]
            ]}), encoding="utf-8")
            result = cluster.command(first_leader, "record", "--workload", str(workload),
                                     "--output", str(recorded))
            if result != {"recorded": 4, "unknown_writes": 0, "rejected": 0, "checked": False}:
                raise CheckFailure("native_workload_recording_failed")
            checked = subprocess.run([str(binary), "check", str(recorded)],
                                     capture_output=True, timeout=8, check=False, **hidden_options())
            if checked.returncode != 0:
                raise CheckFailure("recorded_native_history_failed_check")
            operations = json.loads(recorded.read_text(encoding="utf-8"))["operations"]
            if (operations[1]["outcome"] != {"status": "put_result", "previous": "first"}
                    or operations[3]["outcome"] != {"status": "ok", "value": "second"}):
                raise CheckFailure("recorded_native_observations_incorrect")
            cluster.put(first_leader, "before-failover", "retained-one")
            cluster.kill(first_leader)
            second_leader = cluster.leader()
            if second_leader == first_leader:
                raise CheckFailure("dead_leader_selected")
            cluster.expect(second_leader, "before-failover", "retained-one")
            cluster.put(second_leader, "before-restart", "retained-two")
            cluster.close()

            # Membership must recover from disk; do not initialize again.
            cluster.start()
            recovered_leader = cluster.leader()
            cluster.expect(recovered_leader, "before-failover", "retained-one")
            cluster.expect(recovered_leader, "before-restart", "retained-two")
            cluster.close()
            cluster.reject_changed_identity()
        finally:
            cluster.close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="?", type=Path)
    args = parser.parse_args()
    binary = args.binary or Path("target/debug") / (
        "quorumlens.exe" if os.name == "nt" else "quorumlens"
    )
    if not binary.is_file():
        print("native_cli: failed (binary_missing)")
        return 1
    try:
        run(binary.resolve())
    except CheckFailure as error:
        print(f"native_cli: failed ({error})")
        return 1
    except (OSError, ValueError):
        print("native_cli: failed (test_environment_error)")
        return 1
    print("native_cli: passed (recorded_workload, leader_kill, full_restart, retained_values, identity_rejection)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
