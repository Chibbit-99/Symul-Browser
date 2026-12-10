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


def install_user(args):
    require((platform.system(), platform.machine()) == ("Linux", "x86_64")
            and UID != 0 and UID == os.geteuid() and os.getgid() == os.getegid(),
            "Install as an ordinary Linux x86-64 user.")
    if DEBIAN13_ONLY and args.command == "install":
        distro = platform.freedesktop_os_release()
        require(distro.get("ID") == "debian" and distro.get("VERSION_ID") == "13",
                "This installer candidate targets Debian 13 x86-64.")
    root, desktop = install_paths()
    launcher = root / "symul-launcher"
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
    with verified_archive(args) as (bundle, temporary):
        snapshot = temporary / "verified-launcher"
        fd = os.open(args.launcher, os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as source, snapshot.open("xb") as destination:
            require(stat.S_ISREG(os.fstat(source.fileno()).st_mode), "Expected a regular launcher file.")
            digest, size = copy_hashed(source, destination, MAX_FILE)
        require(size and digest == args.launcher_sha256, "Launcher SHA-256 mismatch.")
        snapshot.chmod(0o700)
        install_directory(root)
        with installer_lock(root):
            versions = install_directory(root / "versions")
            install_directory(root / "profiles")
            candidate = versions / args.source_commit
            require(not candidate.exists() or
                    load_json(candidate / "MANIFEST.json") == load_json(bundle / "MANIFEST.json"),
                    "The installed build ID already identifies a different bundle.")
            if not candidate.exists():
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

    if not (root / "installed-selection").exists():
        subprocess.run([str(launcher), "--installed", "initialize", args.source_commit], check=True)
    write_desktop(desktop, launcher)
    print(f"Installed {args.source_commit} under {root}. Open Symul Browser from the applications menu.")


def install_main():
    parser = argparse.ArgumentParser(description="Verify and install Symul for the current Linux user.")
    commands = parser.add_subparsers(dest="command", required=True)
    install = commands.add_parser("install")
    for name in ("archive", "sha256", "source-commit", "launcher", "launcher-sha256"):
        install.add_argument("--" + name, required=True)
    install.add_argument("--scratch-parent")
    commands.add_parser("uninstall")
    args = parser.parse_args()
    if args.command == "install" and args.scratch_parent is None:
        args.scratch_parent = str(Path.home().resolve())
    try:
        install_user(args)
    except (OSError, ValueError, tarfile.TarError, EOFError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Symul installation: {error}\n")
