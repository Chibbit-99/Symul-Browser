"""Entry point appended to the existing verifier in the standalone install.sh."""

import fcntl


def install_directory(path):
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = path.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == UID
            and stat.S_IMODE(info.st_mode) == 0o700, "Expected a private Symul directory.")
    return path


def install_paths():
    home = Path.home()
    data = Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    require(data.is_absolute(), "Use an absolute XDG data directory.")
    data.mkdir(parents=True, exist_ok=True)
    data = data.resolve(strict=True)
    require(not any(char.isspace() or char == ":" for char in str(data)),
            "The CEF loader needs an XDG data path without whitespace or colons.")
    return data / "symul", data / "applications/org.symul.BrowserUser.desktop"


@contextmanager
def installer_lock(root):
    directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield
    finally:
        os.close(directory)


def write_desktop(path, launcher):
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = str(launcher)
    require(not any(ord(char) < 32 for char in raw), "Unsupported desktop launcher path.")
    command = raw.replace("\\", "\\\\\\\\").replace("%", "%%")
    for char in ('"', '$', '`'):
        command = command.replace(char, "\\\\" + char)
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False, encoding="utf-8") as output:
        staged = Path(output.name)
        try:
            output.write("[Desktop Entry]\nType=Application\nName=Symul Browser\n"
                         f'Exec="{command}" --installed\n'
                         "Icon=web-browser\nTerminal=false\nCategories=Network;WebBrowser;\n"
                         "StartupWMClass=org.symul.BrowserUser\n")
            output.flush()
            os.fsync(output.fileno())
            staged.replace(path)
        finally:
            staged.unlink(missing_ok=True)


def check_update(root, launcher, candidate, launcher_digest):
    """Refuse to turn an update of an existing browser into first-use setup."""
    for path in (root / "installed-selection", launcher):
        info = path.lstat()
        require(stat.S_ISREG(info.st_mode) and info.st_uid == UID
                and info.st_nlink == 1 and not info.st_mode & 0o022,
                "Expected an existing private Symul installation.")
    selection = root / "installed-selection"
    require(selection.stat().st_size <= 255, "Invalid Symul installed selection.")
    entries = selection.read_text(encoding="utf-8").splitlines()
    record = r"[a-f0-9]{40} profile-[A-Za-z0-9]{12}"
    require(len(entries) == 2 and re.fullmatch(record, entries[0])
            and (entries[1] == "-" or re.fullmatch(record, entries[1])),
            "Invalid Symul installed selection.")
    active, _ = entries[0].split(" ", 1)
    require(active != candidate,
            "Choose a different build to update the existing Symul installation.")
    require(launcher.stat().st_size <= 32 * 1024**2
            and hashlib.sha256(launcher.read_bytes()).hexdigest() == launcher_digest,
            "The installed launcher does not match this candidate. Nothing was replaced.")


def check_staged_update(existing, verified):
    """A retry may reuse a staged build only if every byte still matches."""
    manifest = verified / "MANIFEST.json"
    digests = {name: item["sha256"] for name, item in load_json(manifest)["files"].items()}
    digests["MANIFEST.json"] = hashlib.sha256(manifest.read_bytes()).hexdigest()
    for folder, dirs, files in os.walk(verified):
        source = Path(folder)
        target = existing / source.relative_to(verified)
        info = target.lstat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == UID and not info.st_mode & 0o022,
                "Unsafe staged update directory.")
        with os.scandir(target) as entries:
            actual = {entry.name for entry in entries}
        require(actual == set(dirs) | set(files), "Staged update files do not match the candidate.")
        for name in files:
            path = target / name
            origin = source / name
            info, expected = path.lstat(), origin.stat()
            require(stat.S_ISREG(info.st_mode) and info.st_uid == UID and info.st_nlink == 1
                    and info.st_size == expected.st_size
                    and stat.S_IMODE(info.st_mode) == stat.S_IMODE(expected.st_mode),
                    "Unsafe staged update file.")
            with path.open("rb") as current:
                require(hashlib.file_digest(current, "sha256").hexdigest()
                        == digests[origin.relative_to(verified).as_posix()],
                        "A staged update file does not match the verified candidate.")


def install_user(args):
    require((platform.system(), platform.machine()) == ("Linux", "x86_64")
            and UID != 0 and UID == os.geteuid() and os.getgid() == os.getegid(),
            "Install as an ordinary Linux x86-64 user.")
    if DEBIAN13_ONLY and args.command in ("install", "update"):
        distro = platform.freedesktop_os_release()
        require(distro.get("ID") == "debian" and distro.get("VERSION_ID") == "13",
                "This installer candidate targets Debian 13 x86-64.")
    root, desktop = install_paths()
    launcher = root / "symul-launcher"
    updating = args.command == "update"
    if args.command == "uninstall":
        install_directory(root)
        with installer_lock(root):
            desktop.unlink(missing_ok=True)
            launcher.unlink(missing_ok=True)
            versions = root / "versions"
            if versions.exists():
                shutil.rmtree(install_directory(versions))
        print(f"Removed Symul binaries and shortcut. Profiles kept in {root / 'profiles'}.")
        return

    require(SHA256.fullmatch(args.launcher_sha256), "Supply an independently trusted launcher SHA-256.")
    if updating:
        print("Symul update: verifying the downloaded archive and launcher.", flush=True)
    with verified_archive(args) as (bundle, temporary):
        snapshot = temporary / "verified-launcher"
        fd = os.open(args.launcher, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as source, snapshot.open("xb") as destination:
            require(stat.S_ISREG(os.fstat(source.fileno()).st_mode), "Expected a regular launcher file.")
            digest, size = copy_hashed(source, destination, MAX_FILE)
        require(size and digest == args.launcher_sha256, "Launcher SHA-256 mismatch.")
        snapshot.chmod(0o700)
        if updating:
            require(root.is_dir() and not root.is_symlink(),
                    "Install and open Symul before updating it.")
        install_directory(root)
        with installer_lock(root):
            if updating:
                check_update(root, launcher, args.source_commit, digest)
            versions = install_directory(root / "versions")
            install_directory(root / "profiles")
            candidate = versions / args.source_commit
            staged_already = os.path.lexists(candidate)
            if staged_already:
                if updating:
                    print("Symul update: checking the retained build files.", flush=True)
                    check_staged_update(candidate, bundle)
                else:
                    require(load_json(candidate / "MANIFEST.json") == load_json(bundle / "MANIFEST.json"),
                            "The installed build ID already identifies a different bundle.")
            else:
                # Temporary directory lives on the install filesystem, so promotion is a rename.
                with tempfile.TemporaryDirectory(prefix=".install-", dir=versions) as work:
                    staged = Path(work) / "bundle"
                    shutil.copytree(bundle, staged)
                    staged.rename(candidate)
            if launcher.exists():
                require(not launcher.is_symlink() and hashlib.sha256(launcher.read_bytes()).hexdigest() == digest,
                        "A different launcher is installed. Use the separate launcher replacement path.")
            else:
                with tempfile.TemporaryDirectory(prefix=".install-", dir=root) as work:
                    staged = Path(work) / launcher.name
                    shutil.copy2(snapshot, staged)
                    staged.replace(launcher)

    if updating:
        # The native launcher owns the session lock, profile snapshot, trial
        # readiness, activation and rollback. Never write selection here.
        print("Symul update: starting the verified browser trial.", flush=True)
        os.execv(launcher, [str(launcher), "--installed", "trial", args.source_commit])

    if not (root / "installed-selection").exists():
        subprocess.run([str(launcher), "--installed", "initialize", args.source_commit], check=True)
    write_desktop(desktop, launcher)
    print(f"Installed {args.source_commit} under {root}. Open Symul Browser from the applications menu.")


def install_main():
    parser = argparse.ArgumentParser(description="Verify and install Symul for the current Linux user.")
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("install", "update"):
        action = commands.add_parser(command)
        for name in ("archive", "sha256", "source-commit", "launcher", "launcher-sha256"):
            action.add_argument("--" + name, required=True)
        action.add_argument("--scratch-parent")
    commands.add_parser("uninstall")
    args = parser.parse_args()
    if args.command in ("install", "update") and args.scratch_parent is None:
        args.scratch_parent = str(Path.home().resolve())
    try:
        install_user(args)
    except (OSError, ValueError, tarfile.TarError, EOFError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Symul installation: {error}\n")
