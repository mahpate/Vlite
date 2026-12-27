"""Run the Linux encrypted tenant lifecycle against a fresh loopback Azurite."""

import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "deploy/azure-container-apps/ha/standalone-fixture/local-topology.py"
UBUNTU = "ubuntu@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391"
AZURITE = "mcr.microsoft.com/azure-storage/azurite@sha256:c26024d62bf4a5b88a40968afd217234c00e1fc9a4790dc6105d1ca7979f6eec"
CUSTODY = "server::tenant_provisioning::admin::tests::custody::linux::"
DELIVERY = CUSTODY + "delivery::"
CASES = [
    DELIVERY + "generated_dashboard_profiles_reach_installer_delivery",
    DELIVERY + "installer_process::dashboard_installer_starts_a_pending_encrypted_writer",
    CUSTODY + "first_writer::encrypted_create_reopens_its_original_slot_and_archive_on_azurite",
    CUSTODY + "first_writer::generated_successor_starts_an_encrypted_pending_writer",
    CUSTODY + "first_writer::dedicated_create_records_one_reader_after_authenticated_writer_readiness",
    "server::writer_authority::disposable::tests::flow::restart::encrypted_checkpoint_survives_sigkill_on_azurite",
]


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def main():
    fixture = runpy.run_path(str(FIXTURE))
    build = output("cargo", "build", "--locked", "--features", "server", "--bin", "vlite-server",
                   "--message-format=json-render-diagnostics")
    server, = (item["executable"] for item in map(json.loads, build.splitlines())
               if item.get("executable") and item["target"]["name"] == "vlite-server")
    subprocess.run(["docker", "pull", "--quiet", UBUNTU], check=True)
    image = output("docker", "image", "inspect", "--format", "{{.Id}}", UBUNTU)
    emulator = output("docker", "run", "-d", "--log-driver=none", "-p", "127.0.0.1::10000",
                      AZURITE, "azurite-blob", "--blobHost", "0.0.0.0", "--skipApiVersionCheck")
    if not re.fullmatch("[0-9a-f]{64}", emulator):
        raise RuntimeError("Docker did not return an emulator container ID")
    try:
        address = output("docker", "port", emulator, "10000/tcp")
        if not re.fullmatch(r"127\.0\.0\.1:[0-9]+", address):
            raise RuntimeError("Azurite must use a private loopback port")
        endpoint = f"http://{address}/{fixture['ACCOUNT']}"
        fixture["wait_for"]("Azurite", lambda: fixture["container"](endpoint, "archive") == 201, 40)
        for name in ("sets", "coordination", "control-projection", "control-coordination"):
            if fixture["container"](endpoint, name) != 201:
                raise RuntimeError(f"could not create fresh {name} container")
        with tempfile.TemporaryDirectory(prefix="vlite-installer-") as temp:
            env = {k: v for k, v in os.environ.items() if not k.startswith(("VLITE_", "AZURITE_"))}
            env.update(TMPDIR=temp, VLITE_INSTALLER_SERVER=server, VLITE_INSTALLER_RUNTIME=image,
                       VLITE_AZURITE_ACCOUNT_KEY=fixture["KEY_TEXT"], VLITE_AZURITE_BLOB_ENDPOINT=endpoint,
                       CONTAINER_APP_REPLICA_NAME="writer-local")
            result = subprocess.run(["cargo", "test", "--locked", "--color", "never", "--features", "server",
                                     "--lib", "--", "--ignored", "--exact", "--test-threads=1", *CASES],
                                    cwd=ROOT, env=env, text=True, capture_output=True)
            # Do not publish captured assertions or payloads from the credential fixture.
            panic = re.compile(r"thread '(server::(?:tenant_provisioning|writer_authority)::[\w:]+)' .*panicked at ([\w/]+\.rs:\d+:\d+)")
            for line in result.stdout.splitlines():
                if re.fullmatch(r"test result: (?:ok|FAILED)\. [0-9a-z.; ]+", line):
                    print(line)
                elif match := panic.match(line):
                    print(f"{match[1]} failed at {match[2]}")
            if result.returncode:
                for line in result.stderr.splitlines():
                    if match := re.match(r"^error\[(E\d+)\]: ", line):
                        print(f"Rust compilation failed: {match[1]}")
            result.check_returncode()
            if f"test result: ok. {len(CASES)} passed; 0 failed; 0 ignored;" not in result.stdout:
                raise RuntimeError("not all encrypted installer tests ran")
    finally:
        subprocess.run(["docker", "rm", "-f", emulator], check=True)


if __name__ == "__main__":
    main()
