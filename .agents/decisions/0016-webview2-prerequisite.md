# WebView2 prerequisite

## Context

Desktop depends on the WebView2 Runtime, which current Windows installations normally include. Shipping or downloading Microsoft's bootstrapper would add a build input and network behavior that the user did not request.

## Decision

In `InitializeSetup`, read the `pv` value of `Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` under HKLM in the 32-bit view and under HKCU. The runtime is present when either value exists and is neither empty nor `0.0.0.0`. Otherwise setup aborts before installing anything and shows a message in the selected language, Spanish or English, with the official download page `https://developer.microsoft.com/microsoft-edge/webview2/`. The build neither embeds nor downloads a bootstrapper.

## Consequences

A machine without the runtime installs it manually and reruns setup. Silent setup on such a machine exits with an error code. The installer smoke covers the present branch on the development machine. The missing branch is verified by reviewing the `[Code]` section, since the runtime is not removed for a test. Uninstall leaves the runtime alone.
