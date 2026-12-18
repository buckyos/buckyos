#!/usr/bin/env -S uv run

import argparse
import filecmp
import json
from contextlib import contextmanager, nullcontext
import os
import shutil
import subprocess
import sys
import platform
import re
import tempfile
import time
import tomllib
from pathlib import Path


DEVKIT_SPEC = "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main"
SCRIPT_DIR = Path(__file__).resolve().parent
SDK_TOOL_DIR = SCRIPT_DIR / "rootfs" / "libexec" / "buckyos-tool"

build_dir = os.path.dirname(os.path.abspath(__file__))

# after run build.py ,use this script to restart the dev buckyos system
# 1) killall process
# 2) update files to /opt/buckyos (--all to update all files to /opt/buckyos)
# 3) convert the data that stayed to the formats of the installed build (migrate_data)
# 4) start the system (node_daemon, as root on Linux; on macOS the BuckyOS Runtime LaunchAgent);
#    an extension package seeded from an older bin/ext-tools seed is seeded again (drop_stale_ext_tools_seed)


def _command_names(command: str) -> list[str]:
    if os.name == "nt":
        return [f"{command}.exe", f"{command}.cmd", f"{command}.bat", command]
    return [command]


def _find_command(command: str) -> str | None:
    for name in _command_names(command):
        path = shutil.which(name)
        if path is not None:
            return path

    bin_dir = Path(sys.executable).parent
    for name in _command_names(command):
        candidate = bin_dir / name
        if candidate.exists():
            return str(candidate)

    return None


def _print_help() -> int:
    script_path = SCRIPT_DIR / "start.py"
    print(
        "\n".join(
            [
                "BuckyOS development startup helper",
                "",
                "Stops existing BuckyOS processes, updates installed files by default,",
                "converts existing data to this build's formats (node_updater migrate),",
                "and starts node_daemon from BUCKYOS_ROOT (on macOS in a GUI session:",
                "binds the root to you and starts the BuckyOS Runtime LaunchAgent).",
                "On Linux files are updated as you and node_daemon runs as root through sudo,",
                "like the packaged system service. --all activates as you: Agents you enable",
                "for the host run commands on this machine as your account.",
                "",
                "Usage:",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)} [options]",
                f"  cd {SCRIPT_DIR} && uv run ./start.py [options]",
                "",
                "Options:",
                "  --all                 Fresh dev install before startup; preserve etc/devenv.json.",
                "  --reinstall [GROUP]   Fresh install before startup, optionally running make_config.ts GROUP.",
                "  --skip-update         Skip file update and only restart BuckyOS.",
                "  --skip-migrate        Start without converting existing data; services refuse data in an old format.",
                f"                        What a conversion replaces is kept in BUCKYOS_ROOT/{MIGRATE_DIR}/<time>/.",
                "  --wipe-data           With --all/--reinstall: permanently delete local Zone data, including",
                "                        data/, storage/ (named store), var/, app instance volumes and migration",
                "                        backups. Skip migration. External store directories are not erased.",
                "  --edition full|lite   With --all/--reinstall GROUP: the product edition to install",
                "                        (lite = BuckyOS Desktop Lite, no containers; default full).",
                "  -h, --help            Show this help message.",
                "",
                "Common examples:",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)}",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)} --all",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)} --all --edition lite",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)} --reinstall release",
                f"  uv run {script_path.relative_to(SCRIPT_DIR.parent)} --skip-update",
            ]
        )
    )
    return 0


def _sdk_tool_distribution_ready() -> bool:
    runtime_name = "deno.exe" if os.name == "nt" else "deno"
    required = (
        SDK_TOOL_DIR / "distribution.json",
        SDK_TOOL_DIR / "cli" / "system_bootstrap.ts",
        SDK_TOOL_DIR / "runtime" / runtime_name,
    )
    missing = [path for path in required if not path.is_file()]
    if not missing:
        return True

    print(f"Missing generated SDK/Tool distribution: {SDK_TOOL_DIR}")
    print("Missing required files:")
    for path in missing:
        print(f"  - {path.relative_to(SCRIPT_DIR)}")
    print(
        "Generate it first from the local websdk source with `uv run buckyos-build.py`."
    )
    return False


def _prepare_ext_tools() -> None:
    subprocess.run([sys.executable, str(SCRIPT_DIR / "tools" / "prepare_ext_tools.py")])


def _ext_tools_ready() -> None:
    """Without the seed the system runs, only without the extension tools: say so and go on."""
    if not (SCRIPT_DIR / "rootfs" / "bin" / "ext-tools" / "ext_tools.json").is_file():
        print(
            "No ext-core seed in rootfs/bin/ext-tools: extended runtimes will miss ffmpeg, pandoc and the rest.\n"
            f"Get it with `{sys.executable} tools/prepare_ext_tools.py` "
            "(or build one with publish/exttool/ext-core/build.sh and pass it with --local)."
        )


def drop_stale_ext_tools_seed(buckyos_root: Path) -> list[str]:
    """node_daemon seeds a package from bin/ext-tools only into a tools root that has no record of it, so that a newer
    installer never replaces a node's version. A dev tree gets newer seeds all the time: a package the seed put there
    (origin `seed`) whose payload is not the deployed seed's loses its record, and node_daemon seeds it again when it
    starts. A package the Zone asked for (origin `desired`) is the Zone's and stays. Returns the ids it dropped."""
    pin_dir = buckyos_root / "bin" / "ext-tools"
    try:
        packages = json.loads((pin_dir / "ext_tools.json").read_text(encoding="utf-8"))["packages"]
    except (OSError, ValueError, KeyError, TypeError):
        return []
    if not isinstance(packages, dict):
        return []
    dropped = []
    for package_id, package in packages.items():
        record_path = buckyos_root / "tools" / "installs" / f"{package_id}.json"
        try:
            record = json.loads(record_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(record, dict) or not isinstance(package, dict) or record.get("origin") != "seed":
            continue
        seed = (package.get("platforms") or {}).get(record.get("platform"))
        if not isinstance(seed, dict) or not seed.get("file") or seed.get("sha256") == record.get("payload_digest"):
            continue
        # node_daemon seeds only from a tar that is there: without it the record is all the node has.
        if not (pin_dir / str(seed["file"])).is_file():
            continue
        try:
            record_path.unlink()
        except OSError as error:
            print(f"ext-tools: {package_id} stays at {record.get('version')}: cannot remove {record_path}: {error}")
            continue
        print(
            f"ext-tools: {package_id} {record.get('version')} came from an older seed; "
            f"node_daemon seeds {package.get('version')} when it starts"
        )
        dropped.append(package_id)
    return dropped


def _run_command(command: str, args: list[str]) -> int:
    executable = _find_command(command)
    if executable is None:
        print(f"{command} not found in the current uv runtime.")
        print("Please re-run this script with `uv run src/start.py ...`")
        print(f"or install `{DEVKIT_SPEC}`.")
        return 127

    return subprocess.run(
        [executable] + args,
        env=os.environ.copy(),
        **_windows_subprocess_kwargs(),
    ).returncode


def _run_make_config(config_group_name: str, target_root: Path, edition: str | None = None) -> None:
    executable = _find_command("deno")
    if executable is None:
        raise RuntimeError("deno not found. make_config.ts requires Deno >= 2.2")

    env = os.environ.copy()
    env["BUCKYOS_ROOT"] = str(target_root)
    result = subprocess.run(
        [
            executable,
            "run",
            "-A",
            "make_config.ts",
            config_group_name,
            "--rootfs",
            str(target_root),
        ]
        + (["--edition", edition] if edition else []),
        cwd=build_dir,
        env=env,
        **_windows_subprocess_kwargs(),
    ).returncode
    if result != 0:
        raise RuntimeError(f"make_config.ts failed with return code {result}")


def _check_dev_boot_override(group: str | None) -> None:
    if group not in ("dev", "devtest_ood1"):
        return
    path = Path.home() / ".buckycli" / "buckyos_boot.toml"
    key = "services/aicc/settings"
    schema = "buckyos.aicc.settings.v1"
    try:
        source = path.read_bytes().decode("utf-8")
    except FileNotFoundError:
        return
    except (OSError, UnicodeDecodeError):
        raise ValueError(f"Cannot read {path} to validate {key} (expected schema {schema})") from None

    # Match the multiline entries that make_config.ts actually merges. The last
    # override of a key wins. Let Scheduler check dynamic values after rendering.
    entries = re.finditer(
        r'^[^\S\n]*"([^"\n]+)"[^\S\n]*=[^\S\n]*"""\n[\s\S]*?\n"""[ \t]*\n?',
        source,
        re.MULTILINE,
    )
    block = None
    for entry in entries:
        if entry[1] == key:
            block = entry[0]
    if block is None or "{%" in block:
        return
    try:
        value = json.loads(tomllib.loads(block)[key])
    except (ValueError, RecursionError):
        if "{{" in block:
            return
        value = None
    marker = value.get("schema") if isinstance(value, dict) else None
    if marker == schema or (isinstance(marker, str) and "{{" in marker):
        return
    raise ValueError(f'{path}: {key} must be a JSON object with "schema": "{schema}"')


def _windows_subprocess_kwargs(detached: bool = False) -> dict[str, object]:
    if platform.system() != "Windows":
        return {}

    startupinfo = subprocess.STARTUPINFO()
    startupinfo.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startupinfo.wShowWindow = subprocess.SW_HIDE

    creationflags = subprocess.CREATE_NO_WINDOW
    if detached:
        creationflags |= subprocess.CREATE_NEW_PROCESS_GROUP

    return {
        "startupinfo": startupinfo,
        "creationflags": creationflags,
    }


def _spawn_background(args: list[str], env: dict[str, str]) -> int:
    if platform.system() == "Windows":
        proc = subprocess.Popen(
            args,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            close_fds=True,
            **_windows_subprocess_kwargs(detached=True),
        )
        return proc.pid

    proc = subprocess.Popen(
        args,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        preexec_fn=os.setsid,
        close_fds=True,
    )
    return proc.pid


def resolve_buckyos_root() -> Path:
    """Resolve BUCKYOS_ROOT using env first, then platform defaults."""
    buckyos_root = os.environ.get("BUCKYOS_ROOT")
    if buckyos_root:
        print(f"Using BUCKYOS_ROOT: {buckyos_root}")
        return Path(buckyos_root).expanduser()

    if platform.system() == "Windows":
        default_root = r"C:\buckyos"
    else:
        default_root = "/opt/buckyos"

    print(f"BUCKYOS_ROOT not set, using default: {default_root}")
    return Path(default_root).expanduser()


@contextmanager
def _preserve_devenv_config(enabled: bool):
    if not enabled:
        yield None
        return

    devenv_path = resolve_buckyos_root() / "etc" / "devenv.json"
    if not devenv_path.is_file():
        yield None
        return

    with tempfile.TemporaryDirectory(prefix="buckyos-devenv-") as temporary:
        backup_path = Path(temporary) / "devenv.json"
        shutil.copy2(devenv_path, backup_path)
        try:
            yield devenv_path
        finally:
            devenv_path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(backup_path, devenv_path)


def kill_all_processes() -> bool:
    """Kill all related BuckyOS processes"""
    print("Stopping all BuckyOS processes...")
    
    # Import and execute killall.py functions directly
    try:
        import stop
        # Execute the main logic of killall.py
        stop.stop_all()
        print("All processes stopped")
        return True
    except ImportError as e:
        print(f"Failed to import killall module: {e}")
        sys.exit(1)
    except Exception as e:
        print(f"Warning: Some processes may not have been stopped: {e}")
        return False


def _root_access_ready() -> bool:
    import stop

    if not stop.needs_root() or subprocess.run(["sudo", "true"]).returncode == 0:
        return True
    print("On Linux node_daemon runs as root, like the packaged system service: start.py needs sudo.")
    return False


def take_back_install_tree(buckyos_root: Path, install_all: bool) -> None:
    import stop

    if not stop.needs_root():
        return
    import pwd

    user = pwd.getpwuid(os.getuid())
    owner = f"{user.pw_uid}:{user.pw_gid}"
    if install_all:
        if buckyos_root.exists() and buckyos_root.stat().st_uid != user.pw_uid:
            subprocess.run(["sudo", "chown", "-h", owner, str(buckyos_root)], check=True)
        names = ("bin", "libexec", "licenses", "etc", "local", "security", "logs", "data", "storage")
    else:
        names = ("bin", "libexec", "etc", "data/cache")
    paths = [str(buckyos_root / name) for name in names if (buckyos_root / name).exists()]
    if paths:
        subprocess.run(["sudo", "chown", "-R", owner, *paths], check=True)


def _check_wipe_root(root: Path) -> None:
    if root == root.parent or root == (SCRIPT_DIR / "rootfs").resolve():
        raise ValueError(f"Unsafe BuckyOS installation path for --wipe-data: {root}")
    if not root.exists() or not any(root.iterdir()):
        return
    markers = (
        "bin/node-daemon", "etc/node_identity.json", "storage/named_store.json",
        "storage/named_store1", "var/named_store.json", ".node-updater",
    )
    if not any((root / marker).exists() for marker in markers):
        raise ValueError(f"Refusing --wipe-data in an unrecognized installation: {root}")
    for name in ("bin", ".node-updater"):
        if (root / name).is_symlink() or (root / name).is_junction():
            raise ValueError(f"Unsafe link for --wipe-data: {root / name}")


def _wipe_instance_volumes(root: Path) -> None:
    import stop

    apps = root / "storage" / "apps"
    if not (root / "bin/node-daemon").is_dir() or not apps.is_dir() or apps.resolve() != apps:
        return
    if not stop._product_runs_containers():
        return
    keys = {
        p.name for p in apps.iterdir()
        if re.fullmatch(r"[0-9a-f]{64}", p.name) and p.is_dir() and not p.is_symlink() and not p.is_junction()
    }
    if not keys:
        return
    runtime, _ = stop._container_program()
    volumes = subprocess.run(
        [runtime, "volume", "ls", "--format={{.Name}}"],
        stdout=subprocess.PIPE, text=True, check=True, **_windows_subprocess_kwargs(),
    )
    for name in volumes.stdout.splitlines():
        match = re.fullmatch(r"buckyos-instance-([0-9a-f]{64})(?:-safe-[0-9]+)?", name)
        if match and match[1] in keys:
            subprocess.run([runtime, "volume", "rm", name], check=True, **_windows_subprocess_kwargs())


def wipe_zone_data(buckyos_root: Path | str) -> None:
    import stop

    root = Path(buckyos_root).resolve()
    if stop.needs_root():
        command = [sys.executable, "-B", "-c", "import start, sys; start.wipe_zone_data(sys.argv[1])", str(root)]
        subprocess.run(stop.as_root(command), cwd=SCRIPT_DIR, check=True)
        return

    _check_wipe_root(root)
    lock = root / ".node-updater" / "lock"
    if lock.is_symlink() or lock.is_junction():
        raise ValueError(f"Unsafe migration lock for --wipe-data: {lock}")
    with (lock.open("rb") if os.name == "posix" and lock.is_file() else nullcontext()) as handle:
        if handle is not None:
            import fcntl

            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise ValueError(f"Another node_updater operation holds {lock}") from None
        _wipe_instance_volumes(root)
        for name in ("data", "storage", "var", "cache", "tmp", "bin/applist.json", MIGRATE_DIR, ".node-updater"):
            target = root / name
            if not target.exists() and not target.is_symlink():
                continue
            print(f"Wiping {target} ...")
            if target.is_symlink() or not target.is_dir():
                target.unlink()
            else:
                shutil.rmtree(target)


def update_files(install_all=False,config_group_name=None,edition=None):
    """Update files to installation directory"""
    print("Updating files...")

    try:
        install_args = ["--app=buckyos"]
        if install_all:
            install_args.append("--all")

        result = _run_command("buckyos-update", install_args)
        if result != 0:
            raise RuntimeError(f"buckyos-update failed with return code {result}")

        if config_group_name:
           target_root = resolve_buckyos_root()
           _run_make_config(config_group_name, target_root, edition)
        print("Files updated successfully")
    except Exception as e:
        print(f"Failed to update files: {e}")
        sys.exit(1)


    

TOOLS_VOLUME = "buckyos-tools"
TOOLS_VOLUME_MARKER = ".buckyos-seeded"


def _tools_volume_seeded(docker: str, buckyos_root: Path) -> bool:
    """Whether node_daemon's tools volume already has its first content. The exttool image only seeds that volume when
    node_daemon creates it, so from then on it is never used again (node_daemon paios_images::prepare_exttool).

    On Linux the volume is a bind of $BUCKYOS_ROOT/tools (unless BUCKYOS_TOOLS_VOLUME=plain) and the marker is a file
    here; elsewhere Docker runs in a VM and the volume existing is as close as we get without starting a container.
    """
    if platform.system() == "Linux" and os.environ.get("BUCKYOS_TOOLS_VOLUME") != "plain":
        return (buckyos_root / "tools" / TOOLS_VOLUME_MARKER).is_file()
    inspected = subprocess.run(
        [docker, "volume", "inspect", TOOLS_VOLUME],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        **_windows_subprocess_kwargs(),
    )
    return inspected.returncode == 0


def _missing_paios_images(buckyos_root: Path) -> dict[str, str]:
    """paios images node_daemon would use but cannot find, in local image mode: kind ("aios", "exttool") -> reference.

    Release installs pin the images in bin/paios-images/ and load them from the
    bundled tarballs; dev installs use <repo>:latest-<arch> from the local store
    (repo overridable in etc/devenv.json). node_daemon never pulls either.
    The exttool image is not looked for once the tools volume is seeded.
    """
    if (buckyos_root / "bin" / "paios-images" / "paios_images.json").is_file():
        return {}
    docker = _find_command("docker")
    if docker is None:
        return {}
    arch = "aarch64" if platform.machine().lower() in ("arm64", "aarch64") else "amd64"
    repos = {"aios": "paios/aios", "exttool": "paios/exttool"}
    try:
        overrides = json.loads((buckyos_root / "etc" / "devenv.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        overrides = {}
    if isinstance(overrides, dict):
        for name in repos:
            value = overrides.get(name)
            if isinstance(value, str) and value.strip():
                repos[name] = value.strip()
    missing = {}
    for kind, repo in repos.items():
        if kind == "exttool" and _tools_volume_seeded(docker, buckyos_root):
            continue
        reference = f"{repo}:latest-{arch}"
        inspected = subprocess.run(
            [docker, "image", "inspect", reference],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            **_windows_subprocess_kwargs(),
        )
        if inspected.returncode != 0:
            missing[kind] = reference
    return missing


def _warn_missing_paios_images(buckyos_root: Path) -> None:
    missing = _missing_paios_images(buckyos_root)
    docker = "sudo docker" if os.environ.get("SUDO_USER") else "docker"
    worker = missing.get("aios")
    if worker is not None:
        print("")
        print("!" * 72)
        print(f"WARNING: worker image {worker} missing; Agents and script apps will fail to deploy.")
        print("node_daemon does not pull it. Get it with one of:")
        if worker.startswith("paios/"):
            print(f"  {docker} pull {worker}")
            print("  uv run build.py            (from the repository root; pre-pulls it)")
        print("  ./build_aios --local-test  (build the worker image from local source)")
        print("!" * 72)
    seed = missing.get("exttool")
    if seed is not None:
        print("")
        print(f"Note: seed image {seed} missing. The {TOOLS_VOLUME} volume is new and starts")
        print("without the pre-warmed uv/Deno caches; ext-core and the other extension packages")
        print("still install from bin/ext-tools. node_daemon seeds the volume only when it creates")
        print("it, so to have the caches get the image before that happens:")
        if seed.startswith("paios/"):
            print(f"  {docker} pull {seed}")
        print("  ./build_exttool --image local/exttool-test --arch <arch>  (then set \"exttool\" in etc/devenv.json)")


MACOS_RUNTIME_EXECUTABLE = Path("bin", "node-daemon", "BuckyOS Runtime.app", "Contents", "MacOS", "node_daemon")


def node_daemon_path(buckyos_root: Path) -> Path:
    if platform.system() == "Darwin":
        return buckyos_root / MACOS_RUNTIME_EXECUTABLE
    suffix = ".exe" if platform.system() == "Windows" else ""
    return buckyos_root / "bin" / "node-daemon" / f"node_daemon{suffix}"


def _macos_gui_session() -> bool:
    """A non-root user with an Aqua launchd domain (logged in at the console
    or by fast user switching); sudo, SSH-only and CI root runs are not."""
    if os.geteuid() == 0:
        return False
    return subprocess.run(
        ["launchctl", "print", f"gui/{os.getuid()}"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    ).returncode == 0


def _start_macos_runtime(executable: Path, buckyos_root: Path) -> None:
    """Bind the root to this user and start it as the user's LaunchAgent, the
    same Runtime path a package install uses."""
    user = os.environ.get("USER") or subprocess.run(
        ["id", "-un"], capture_output=True, text=True, check=True
    ).stdout.strip()
    for command in (
        ["service", "register", "--user", user, "--root", str(buckyos_root)],
        ["service", "start", "--root", str(buckyos_root)],
    ):
        result = subprocess.run([str(executable), *command])
        if result.returncode != 0:
            raise RuntimeError(f"{executable.name} {' '.join(command[:2])} failed with return code {result.returncode}")
    print(f"BuckyOS Runtime started as {user}'s LaunchAgent (com.buckyos.runtime)")


MIGRATE_DIR = "migrate-backups"
# Databases of other programs (Agent browsers, tool caches), and the sled stores, which are no SQLite.
MIGRATE_SKIPPED_DIRS = ("data/home", "data/cache", "local/system_config", "local/kmsg")


def _migrate_stores(root: Path) -> list[Path]:
    """What node_updater may convert, relative to the root: the system-config store (a directory) and the SQLite
    databases of the services. A database configured outside the root is not in the list."""
    stores = [Path("local/system_config")] if (root / "local" / "system_config").is_dir() else []
    for top in ("data", "local", "var"):
        for folder, names, files in os.walk(root / top):
            rel = Path(folder).relative_to(root)
            names[:] = [name for name in names if (rel / name).as_posix() not in MIGRATE_SKIPPED_DIRS]
            stores += [rel / name for name in files if name.endswith((".db", ".sqlite"))]
    found = [*root.glob("storage/*/named_store.db"), *root.glob("bin/pkgs/meta_index.db")]
    return sorted(stores + [path.relative_to(root) for path in found])


def _store_files(root: Path, store: Path) -> list[Path]:
    if (root / store).is_dir():
        return sorted(path.relative_to(root) for path in (root / store).rglob("*") if path.is_file())
    files = [store.with_name(store.name + suffix) for suffix in ("", "-wal", "-journal")]
    return [file for file in files if (root / file).is_file()]


def _back_up_store(root: Path, backup: Path, store: Path) -> None:
    (backup / store).parent.mkdir(parents=True, exist_ok=True)
    if (root / store).is_dir():
        shutil.copytree(root / store, backup / store)
        return
    for file in _store_files(root, store):
        shutil.copy2(root / file, backup / file)


def _keep_converted_stores(root: Path, backup: Path, stores: list[Path]) -> list[Path]:
    """Reduce the backup to the stores that are no longer what it holds, and return them."""
    converted = []
    for store in stores:
        files = _store_files(backup, store)
        if files != _store_files(root, store) or not all(
            filecmp.cmp(backup / file, root / file, shallow=False) for file in files
        ):
            converted.append(store)
            continue
        if (backup / store).is_dir():
            shutil.rmtree(backup / store)
        for file in files:
            (backup / file).unlink(missing_ok=True)
        for parent in list(store.parents)[:-1]:
            if any((backup / parent).iterdir()):
                break
            (backup / parent).rmdir()
    return converted


def _run_migrate(updater: Path, root: Path, target_build: str) -> dict:
    """`node_updater migrate`, which changes all of the data or none of it, and its report."""
    try:
        edition = json.loads((root / "etc" / "product.json").read_text(encoding="utf-8"))["edition"]
    except (OSError, ValueError, KeyError):
        edition = "full"
    with tempfile.TemporaryDirectory(prefix="buckyos-migrate-") as temporary:
        result = Path(temporary) / "result.json"
        run = subprocess.run(
            [
                str(updater),
                "migrate",
                "--root",
                str(root),
                "--security-root",
                os.environ.get("BUCKYOS_SECURITY_ROOT") or str(root / "security"),
                "--target-build",
                target_build,
                "--mode",
                "silent",
                "--profile",
                edition,
                "--result",
                str(result),
            ],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            **_windows_subprocess_kwargs(),
        )
        try:
            return json.loads(result.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            reason = run.stderr.strip() or f"node_updater exited with code {run.returncode}"
            return {"status": "migration_failed", "recovery": "incomplete", "reason": reason}


def migrate_data(buckyos_root: Path) -> None:
    """Bring the data that stayed in the root to the formats of the installed build, like a release install does:
    the services only read the current format. Ends the script when the data cannot be converted.

    Skipped while node_updater's formats are the ones the data was last brought to. A conversion may drop data, so the
    stores it replaced are kept in MIGRATE_DIR/<time>/.
    """
    root = buckyos_root.absolute()
    updater = root / "bin" / "node-updater" / f"node_updater{'.exe' if platform.system() == 'Windows' else ''}"
    if not updater.is_file():
        print(f"Warning: {updater} is missing; existing data is not converted to this build's formats.")
        return

    backups = root / MIGRATE_DIR
    done_path = backups / "formats.json"
    backup = backups / time.strftime("%Y%m%d-%H%M%S")
    try:
        identity = json.loads(
            subprocess.run(
                [str(updater), "--identity"],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                check=True,
                **_windows_subprocess_kwargs(),
            ).stdout
        )
        formats = identity["schemas"]
        if done_path.is_file() and json.loads(done_path.read_text(encoding="utf-8")) == formats:
            return

        print("Bringing existing data to this build's formats...")
        backups.mkdir(mode=0o700, exist_ok=True)  # system-config holds keys
        backup.mkdir()
        stores = _migrate_stores(root)
        try:
            for store in stores:
                _back_up_store(root, backup, store)
        except OSError:
            shutil.rmtree(backup, ignore_errors=True)
            raise
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"Failed to prepare the data conversion, BuckyOS is not started: {error}")
        print("The data was not changed. A file in use means that a BuckyOS process is still running.")
        sys.exit(1)

    report = _run_migrate(updater, root, identity["target_build"])
    if report["status"] != "success":
        print("Existing data cannot be brought to this build's formats, BuckyOS is not started:")
        print(f"  {report.get('module', 'node-updater')} {report.get('area', '')}: {report['reason']}")
        if report.get("advice") == "upgrade_buckyos":
            print("It was written by a newer build than this one.")
        if report["recovery"] in ("unchanged", "rolled_back"):
            shutil.rmtree(backup)
            print("The data is as it was. Choose one:")
        else:
            print(f"The conversion was interrupted; the next start undoes or completes it. The data before it: {backup}")
            print("Choose one:")
        print("  repair the data, then                    start.py --skip-update")
        print("  start anyway, services may refuse it     start.py --skip-update --skip-migrate")
        print("  delete the Zone's data for an empty one  start.py --all --wipe-data")
        sys.exit(1)

    converted = _keep_converted_stores(root, backup, stores) if report["changed_areas"] else []
    if converted:
        print("Converted to this build's formats:")
        for store in converted:
            print(f"  {store.as_posix()}")
        print(f"What they were before is in {backup}")
    else:
        shutil.rmtree(backup)
    done_path.write_text(json.dumps(formats, indent=2), encoding="utf-8")


def start_system(migrate=True):
    """Start BuckyOS system"""
    import stop

    if stop.needs_root():
        call = "start.start_system()" if migrate else "start.start_system(migrate=False)"
        result = subprocess.run(
            stop.as_root([sys.executable, "-B", "-c", f"import start; {call}"]),
            cwd=SCRIPT_DIR,
        )
        if result.returncode != 0:
            sys.exit(result.returncode)
        return

    print("Starting BuckyOS system...")
    buckyos_root = resolve_buckyos_root()
    executable = node_daemon_path(buckyos_root)

    if not executable.exists():
        print(f"Error: Cannot find node_daemon executable: {executable}")
        print(f"Please check if the installation directory is correct: {buckyos_root}")
        sys.exit(1)

    # Here, after the re-run as root on Linux: the data and tools/ belong to node_daemon's account.
    if migrate:
        migrate_data(buckyos_root)
    drop_stale_ext_tools_seed(buckyos_root)

    try:
        if platform.system() == "Darwin" and _macos_gui_session():
            _start_macos_runtime(executable, buckyos_root)
        else:
            env = os.environ.copy()
            env['BUCKYOS_ROOT'] = str(buckyos_root)
            args = [str(executable), "--enable_active"]
            if platform.system() == "Darwin":
                print("Warning: not a macOS GUI session (root, sudo or SSH); starting node_daemon directly.")
                print("Desktop control and the login item are unavailable for this run.")
            pid = _spawn_background(args, env)
            print(f"BuckyOS system started: {executable}")
            print(f"node_daemon pid: {pid}")
        print("System is running in background...")
        _warn_missing_paios_images(buckyos_root)

    except Exception as e:
        print(f"Failed to start system: {e}")
        sys.exit(1)

def main(argv: list[str] | None = None) -> int:
    """Main function"""
    args = sys.argv[1:] if argv is None else list(argv)
    if any(arg in {"-h", "--help"} for arg in args):
        return _print_help()

    parser = argparse.ArgumentParser(allow_abbrev=False, add_help=False)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--all", action="store_true")
    mode.add_argument("--reinstall", nargs="?", const="", metavar="GROUP")
    mode.add_argument("--skip-update", action="store_true")
    parser.add_argument("--edition", choices=("full", "lite"))
    parser.add_argument("--wipe-data", action="store_true")
    parser.add_argument("--skip-migrate", action="store_true")
    try:
        options = parser.parse_args(args)
    except SystemExit as error:
        return error.code

    print("=== BuckyOS Development Environment Startup Script ===")
    
    config_group_name = None
    install_all = options.all or options.reinstall is not None
    need_update = not options.skip_update
    if options.all:
        config_group_name = "dev"
    if options.reinstall is not None:
        config_group_name = options.reinstall or None
    if options.edition and not config_group_name:
        print("--edition needs --all or --reinstall GROUP: the edition is part of a fresh install")
        return 2
    if options.wipe_data and not install_all:
        print("--wipe-data needs --all or --reinstall: it empties the Zone of a fresh install")
        return 2

    if need_update and not _sdk_tool_distribution_ready():
        return 2
    try:
        _check_dev_boot_override(config_group_name)
        if options.wipe_data:
            _check_wipe_root(resolve_buckyos_root().resolve())
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 2
    if not _root_access_ready():
        return 2
    if options.all:
        _prepare_ext_tools()
    if need_update:
        _ext_tools_ready()

    with _preserve_devenv_config(options.all) as preserved_devenv:
        # Step 1: Kill all processes
        stopped = kill_all_processes()
        if options.wipe_data:
            if not stopped:
                print("Failed to stop BuckyOS, refusing to wipe Zone data.", file=sys.stderr)
                return 1
            try:
                wipe_zone_data(resolve_buckyos_root())
            except (OSError, ValueError, subprocess.CalledProcessError) as error:
                print(f"Failed to wipe Zone data, BuckyOS is not started: {error}", file=sys.stderr)
                return 1
        if need_update:
            take_back_install_tree(resolve_buckyos_root(), install_all)

        if install_all or need_update:
            # Step 2: Update files
            update_files(install_all,config_group_name,options.edition)
    
    # Step 3: Convert the data that stayed, start system
    if options.skip_migrate or options.wipe_data:
        start_system(migrate=False)
    else:
        start_system()
    
    print("=== BuckyOS Startup Complete ===")
    if preserved_devenv is not None:
        print(f"Note: Preserved local development config: {preserved_devenv}")
        print(
            "Local image overrides in this file still apply. "
            "Remove the aios/exttool overrides and restart to use the default images."
        )
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
