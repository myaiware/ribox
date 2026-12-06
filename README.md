<p align="center"><img src="src-tauri/icons/app-icon.svg" alt="Ribox" width="112"></p>

# ribox
All your web apps in one box - rewritten in Rust for your RAM's sanity.

![Ribox with twelve accounts from ten services in the sidebar and Telegram open](docs/screenshots/overview.png)

Twelve accounts from ten services, two Messenger and two Zalo among them, each in its own separate session

| Two Zalo accounts | Switch account with Cmd+T or Ctrl+T |
| --- | --- |
| ![Zalo Work open, with Zalo Family as a second Zalo account in the sidebar](docs/screenshots/zalo.png) | ![The Switch account dialog listing each account with its site](docs/screenshots/switcher.png) |

<sub>The demo accounts are not signed in, so each page shows the service's sign-in screen</sub>

## Download

Pick the file for your system from the [latest release](https://github.com/myaiware/ribox/releases/latest):

| System | File |
| --- | --- |
| macOS 14 or later, Apple Silicon | `Ribox_<version>_aarch64.dmg` |
| macOS 14 or later, Intel | `Ribox_<version>_x64.dmg` |
| Windows, 64 bit | `Ribox_<version>_x64-setup.exe` or `Ribox_<version>_x64_en-US.msi` |
| Debian, Ubuntu | `Ribox_<version>_amd64.deb` |
| Fedora | `Ribox-<version>-1.x86_64.rpm` |
| Other Linux | `Ribox_<version>_amd64.AppImage` |

The builds are not signed yet:

- macOS: open Ribox once, then allow it in System Settings, Privacy & Security
- Windows: on the SmartScreen warning choose More info, then Run anyway

## License

Ribox is released under the [MIT License](LICENSE)
