#!/usr/bin/env -S uv run

import argparse
import json
from contextlib import contextmanager
import os
import shutil
import subprocess
import sys
import platform
import re
import tempfile
import tomllib
from pathlib import Path


DEVKIT_SPEC = "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main"
SCRIPT_DIR = Path(__file__).resolve().parent
SDK_TOOL_DIR = SCRIPT_DIR / "rootfs" / "libexec" / "buckyos-tool"

build_dir = os.path.dirname(os.path.abspath(__file__))

# after run build.py ,use this script to restart the dev buckyos system
# 1) killall process
# 2) update files to /opt/buckyos (--all to update all files to /opt/buckyos)
# 3) start the system (node_daemon, as root on Linux; on macOS the BuckyOS Runtime LaunchAgent);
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
                "  --wipe-data           With --all/--reinstall: also delete data/ and storage/ (user files,",
                "                        service databases, named store) for an empty Zone; destroys Zone data.",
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


def kill_all_processes():
    """Kill all related BuckyOS processes"""
    print("Stopping all BuckyOS processes...")
    
    # Import and execute killall.py functions directly
    try:
        import stop
        # Execute the main logic of killall.py
        stop.stop_all()
        print("All processes stopped")
    except ImportError as e:
        print(f"Failed to import killall module: {e}")
        sys.exit(1)
    except Exception as e:
        print(f"Warning: Some processes may not have been stopped: {e}")
        # Continue execution even if some processes fail to stop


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

    names = (".",) if install_all else ("bin", "libexec", "etc", "data/cache")
    paths = [str(buckyos_root / name) for name in names if (buckyos_root / name).exists()]
    if paths:
        user = pwd.getpwuid(os.getuid())
        subprocess.run(["sudo", "chown", "-R", f"{user.pw_uid}:{user.pw_gid}", *paths], check=True)


def wipe_zone_data(buckyos_root: Path) -> None:
    """`--wipe-data`: what a fresh install keeps on purpose (data/: user files, RDB
    `user_data` databases and service homes; storage/: the named store) is deleted too."""
    for name in ("data", "storage"):
        target = buckyos_root / name
        if target.exists():
            print(f"Wiping {target} ...")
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
    worker = missing.get("aios")
    if worker is not None:
        print("")
        print("!" * 72)
        print(f"WARNING: worker image {worker} missing; Agents and script apps will fail to deploy.")
        print("node_daemon does not pull it. Get it with one of:")
        if worker.startswith("paios/"):
            print(f"  docker pull {worker}")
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
            print(f"  docker pull {seed}")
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


def start_system():
    """Start BuckyOS system"""
    import stop

    if stop.needs_root():
        result = subprocess.run(
            stop.as_root([sys.executable, "-B", "-c", "import start; start.start_system()"]),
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

    # Here, after the re-run as root on Linux: tools/ belongs to node_daemon's account.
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
    except ValueError as error:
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
        kill_all_processes()
        if need_update:
            take_back_install_tree(resolve_buckyos_root(), install_all)
        if options.wipe_data:
            wipe_zone_data(resolve_buckyos_root())

        if install_all or need_update:
            # Step 2: Update files
            update_files(install_all,config_group_name,options.edition)
    
    # Step 3: Start system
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
