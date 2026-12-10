# Clean Debian 13 x64 VM install evidence

On 2026-12-10 the per-user install fixture exited successfully in a fresh
Debian 13 (trixie) full VM. QEMU 10.0.13 ran the guest kernel using software
emulation. The guest booted from a fresh writable overlay backed by the
Debian Cloud generic amd64 image. The image matched the SHA-512 published
alongside the download. [Debian Cloud image and checksums][image]

| Input | Exact identity |
| --- | --- |
| Debian Cloud image | `debian-13-generic-amd64.qcow2` |
| Image SHA-512 | `57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795` |
| Guest kernel | `6.12.121+deb13-amd64`, x86-64 |
| Browser and fixture source | `d7ad0685dc3f55275d23abb78ad4909765c69ecb` |
| Local build toolchain | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Browser archive | `symul-0.1.0-test-linux-x86_64-d7ad0685dc3f.tar.gz` |
| Archive SHA-256 | `6461529ba873c441a4c14f9203abc8dc130d33e731bffc77b63c7e3cc59e2af7` |
| Bootstrap SHA-256 | `027a17ff7b539e21c73a9b8743ef5b88c1b88e4e14ffeec966e03c7470179931` |
| Launcher SHA-256 | `3bcdbb57ee8beeb56e0e1bda9ff9e9bc2e3f372d509712e4f4742979fd7e25e1` |
| Fixture SHA-256 | `01b8fce597ace253d3cfcb7d7c5dd3053ff106a2b041029fdb45987a37f2c782` |

Guest provisioning installed the stock Debian runtime, GTK/X11 and
test dependencies. The guest could not reach the package mirrors directly,
so the host fetched the dependency closure through the signed Debian APT
index. The VM administrator transferred those packages and installed them
before testing. AppArmor stayed enabled. The guest reported
`kernel.unprivileged_userns_clone=1` and did not expose Ubuntu's
`kernel.apparmor_restrict_unprivileged_userns` setting.

The separate `symul-test` user ran the test with UID and GID 1000 and no
supplementary groups. The test verified checksums inside the VM, ran
`install.sh` to install into fresh per-user data directories, and opened
the actual `org.symul.BrowserUser.desktop` entry through GIO on a disposable
Xvfb display. The fixture checked the installed executable and its
`WM_CLASS`, witnessed the loopback navigation and JavaScript receipt,
and observed an installed-browser descendant with `NoNewPrivs=1` and an
additional seccomp filter. [Installed-browser fixture][fixture]

Both browser launches closed normally. The second launch sent the
`symul_installed=retained` cookie from the first launch. The fixture then
uninstalled the browser and shortcut and confirmed the profile remained
before tearing down the scratch directory. This run covered one locally
built test candidate. It did not test rollback in this VM or qualify a
future signed production artifact.

[image]: https://cloud.debian.org/images/cloud/trixie/latest/
[fixture]: ../scripts/test-linux-user-install.py
