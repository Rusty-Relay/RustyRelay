# USB Low-Latency Mode Guide (Wired Audio)

Using a USB cable removes Wi-Fi jitter completely for the lowest possible audio delay.

## Option A — USB Tethering (Easiest, No Tools Needed)
1. Plug your Android phone into your PC with a USB data cable.
2. On your phone, open **RustyRelay → Connect → Open USB Tethering Settings** and toggle **USB tethering** ON.
3. Return to **RustyRelay** — it scans the USB interface (`rndis`/`usb`/`ncm`) and shows a one-tap **`Connect PC via USB (<IP>)`** button.
4. On your PC, click **Start Streaming** in **RustyRelay** and tap the USB button on your phone.
5. Set the buffer preset to **Ultra** for the tightest wired latency!

## Option B — ADB Port Forward (Developers / Browser Listen over USB)
If you have Android Developer Options + USB debugging enabled:
```powershell
adb reverse tcp:8080 tcp:8080
adb reverse tcp:59101 tcp:59101
```
Then open **`http://127.0.0.1:8080/`** in your phone's browser over pure USB — zero Wi-Fi required!
