[![Build and release](https://github.com/silentred/my-hosts/actions/workflows/release.yml/badge.svg?branch=main)](https://github.com/silentred/my-hosts/actions/workflows/release.yml)

# My Hosts

My Hosts is a desktop app for managing your system's `hosts` file. Organize IPv4 and IPv6 mappings into record sets, switch sets on or off, and use their order to resolve conflicts.

![My Hosts on macOS showing record set priorities and the System Hosts mapping table](docs/my-hosts.png)

## User workflow

1. Open **System Hosts** to inspect your current mappings. On first launch, My Hosts backs up the original file.
2. Create a record set, add mappings such as `192.0.2.10 api.test`, and save it.
3. Enable the set to apply its mappings. Move it above other sets if its entries should take priority. Approve the system permission prompt if asked.
4. Return to **System Hosts** and search for a hostname to verify its mapping.

## Platform targets

My Hosts targets **Windows**, **Linux (GNU)**, and **macOS** on both **x86_64** and **arm64**. The desktop app has been built and tested locally on Apple Silicon.

## Install on macOS

Choose `darwin-arm64` for Apple Silicon or `darwin-amd64` for Intel. Open the DMG, drag **My Hosts.app** onto **Applications**, then eject the disk image. Launch My Hosts from Applications. The app is ad hoc signed and has not been notarized.

To uninstall, quit My Hosts and move it from Applications to the Trash. Your record sets and current system hosts file are preserved.

## Install on Windows

Run the Windows AMD64 installer and approve the administrator prompt. It installs My Hosts in the protected `Program Files\My Hosts` directory, which is required before the app can update the system hosts file. Use **Installed apps** in Windows Settings to uninstall it.

## Documentation

- [Design and usage guide (Simplified Chinese)](docs/design_cn.md)
- [Development guide (Simplified Chinese)](docs/development_cn.md)
