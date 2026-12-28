# The Java that stays

Everything the app does is in Rust. What is left here is the part Android only lets a Java class do: a class the
system creates by name from the manifest, or a callback object a system API calls back into. Each file is held to
that, and calls into Rust (or is called from it over JNI) for the rest.

| File | Why it must be Java |
| --- | --- |
| `Stage.java` | The `NativeActivity` subclass the manifest names: the system creates it. It keeps a hidden `View` with an `InputConnection` (the only way to receive the phone keyboard's composed text), the wake lock and display mode callbacks (`onResume`, `onPause`, `onConfigurationChanged`), and calls the native `trim` from `onTrimMemory`. |
| `Gear.java` | Bluetooth LE scanning for MIDI controllers: results reach only a `ScanCallback` subclass, and the runtime permission ask needs the activity's UI thread. USB HID moved to `crates/port/hid/src/android.rs`. |
| `Pair.java` | Silent-update setup's platform half: a notification with a reply field (answered by an `Intent` to `Installed`), `NsdManager.DiscoveryListener`/`ResolveListener` to find adbd's ports, and `WifiManager.LocalOnlyHotspotCallback`; all are callback classes. The pairing and adb are Rust. |
| `Playing.java` | The `Service` (media playback, named in the manifest) holding the `MediaSession` and its `Callback` for lock-screen and headset buttons. |
| `Mint.java` | The `Service` named in the manifest that runs in its own `:web` process, where a `WebView` makes playback tokens; a WebView needs a Java host. |
| `SignIn.java` | The `Activity` that hosts the Google sign-in `WebView` and its `WebViewClient`. |
| `PickFile.java` | The `Activity` that starts the system file picker and gets its answer in `onActivityResult`. |
| `Update.java` | The `Activity` that hands an APK to `PackageInstaller` and gets its status `PendingIntent` back. |
| `Installed.java` | The `BroadcastReceiver` named in the manifest for the install result. |
| `Helper.java` | Run by `app_process` through ADB as the shell user, for what an app cannot do (`dumpsys`, granting itself permissions): `app_process` takes only a Java `main`. |

`Vault.java` (Keystore sealing) moved to `crates/app/src/google.rs`, `Stage.safe()` (insets and rounded
corners) to `crates/app/src/lib.rs`, and Gear's USB HID (open, claim, interrupt and control transfers) to
`crates/port/hid/src/android.rs`.
