# Android app

The app packages the files in `frontend/`. GitHub Actions builds a test APK on every push:
open the run under **Actions** and download `aruvaam-android-debug`.

The app needs a running Aruvaam server. Tap **Server address** and enter it, for example
`http://192.168.1.10:8080` for a computer on the same Wi-Fi. Test builds allow plain HTTP;
use HTTPS and a signed release build before publishing.

Location permission is used for "Shops near me".
