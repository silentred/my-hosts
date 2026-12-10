# My Hosts

My Hosts is a desktop app for managing your system's `hosts` file. Organize IPv4 and IPv6 mappings into record sets, switch sets on or off, and use their order to resolve conflicts.

## User workflow

1. Open **System Hosts** to inspect your current mappings. On first launch, My Hosts backs up the original file.
2. Create a record set, add mappings such as `192.0.2.10 api.test`, and save it.
3. Enable the set to apply its mappings. Move it above other sets if its entries should take priority. Approve the system permission prompt if asked.
4. Return to **System Hosts** and search for a hostname to verify its mapping.

## Platform targets

My Hosts targets **Windows**, **Linux (GNU)**, and **macOS** on both **x86_64** and **arm64**. The desktop app has been built and tested locally on Apple Silicon.

## Documentation

- [Design and usage guide (Simplified Chinese)](docs/design_cn.md)
- [Development guide (Simplified Chinese)](docs/development_cn.md)
