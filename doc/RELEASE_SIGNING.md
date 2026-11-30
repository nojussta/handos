# Android Release Signing & Key Rotation

Handos builds signed Android Release APKs in [`.github/workflows/release.yml`](../.github/workflows/release.yml) using a self-signed PKCS12 keystore stored in GitHub Actions Secrets. This allows installing and upgrading the app on personal Android devices without a Google Play Developer account.

## GitHub Actions Secrets

[apps/android/app/build.gradle.kts](../apps/android/app/build.gradle.kts) configures the `release` signing config from environment variables populated by `release.yml`:

| Secret | Description |
|--------|-------------|
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded PKCS12 (`.p12` / `.jks`) keystore |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password |
| `ANDROID_KEY_ALIAS` | Key alias inside the keystore (default: `handos`) |
| `ANDROID_KEY_PASSWORD` | Key password (same as keystore password for PKCS12) |

If `ANDROID_KEYSTORE_BASE64` is unset, `release.yml` falls back to building an unsigned/debug APK (`handos-android-alpha.apk`).

## Key Rotation Process

> [!IMPORTANT]
> Android enforces signature continuity for in-place app upgrades. If you rotate to a **new** signing key, you must uninstall the previously installed Handos APK from your Android device before installing an APK signed with the new key (back up any local ECU `.trc` files if needed before uninstalling).

To rotate the release signing key:

1. **Generate a new PKCS12 keystore** (using `openssl` or JDK `keytool`):

   Using `openssl`:
   ```bash
   PASS=$(openssl rand -hex 20)
   openssl req -x509 -newkey rsa:2048 -nodes \
     -keyout key.pem -out cert.pem -days 10000 \
     -subj "/CN=Handos Release/O=Handos"
   openssl pkcs12 -export \
     -in cert.pem -inkey key.pem -out handos-release.p12 \
     -name "handos" -passout "pass:$PASS"
   ```

   Or using JDK `keytool`:
   ```bash
   keytool -genkeypair -v -keystore handos-release.p12 -storetype PKCS12 \
     -keyalg RSA -keysize 2048 -validity 10000 -alias handos
   ```

2. **Update the GitHub Actions secrets** with `gh`:
   ```bash
   base64 -w 0 handos-release.p12 | gh secret set ANDROID_KEYSTORE_BASE64
   printf '%s' "$PASS" | gh secret set ANDROID_KEYSTORE_PASSWORD
   printf 'handos' | gh secret set ANDROID_KEY_ALIAS
   printf '%s' "$PASS" | gh secret set ANDROID_KEY_PASSWORD
   ```

3. **Clean up local temporary key files** (unless you store a separate offline backup in a password manager):
   ```bash
   rm -f key.pem cert.pem handos-release.p12
   ```

4. **Verify**: Trigger the **Release** workflow via `workflow_dispatch` or a `v*` tag (`gh workflow run release.yml`) and confirm it produces `handos-android-release.apk`.
