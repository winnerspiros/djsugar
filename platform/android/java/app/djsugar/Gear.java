package app.djsugar;

import android.Manifest;
import android.app.Activity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelUuid;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Bluetooth MIDI devices found by scanning (not only those paired in the system's settings): Android hands scan
 * results only to a Java ScanCallback object. USB HID is opened and driven from Rust (crates/port/hid).
 * Called from Rust on its own threads; every method is static and safe to call from any thread.
 */
public final class Gear {
    private Gear() {}

    private static final String MIDI = "03b80e5a-ede8-4b33-a751-6ce34ec4c700";
    private static final int ASK = 7;

    // Scanning: what answered, by address, in the order heard.
    private static final Map<String, String> heard = Collections.synchronizedMap(new LinkedHashMap<>());
    private static ScanCallback callback;
    private static BluetoothLeScanner scanner;
    private static volatile boolean scanning;
    /** The code the last scan failed with, as `ScanCallback.onScanFailed` gives it; 0 when none failed. */
    private static volatile int failure;
    private static boolean askedOnce;
    private static final Handler main = new Handler(Looper.getMainLooper());

    /** Scan states: started, Bluetooth off or missing, permission asked for, failed to start. */
    public static final int STARTED = 0, OFF = 1, ASKED = 2, FAILED = 3;

    private static boolean has(Context c, String p) {
        return c.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED;
    }

    /** The permissions a scan needs that the app lacks; asks for them all at once when it can. */
    private static boolean permitted(Context c) {
        List<String> missing = new ArrayList<>();
        if (!has(c, Manifest.permission.BLUETOOTH_SCAN)) missing.add(Manifest.permission.BLUETOOTH_SCAN);
        if (!has(c, Manifest.permission.BLUETOOTH_CONNECT)) missing.add(Manifest.permission.BLUETOOTH_CONNECT);
        if (missing.isEmpty()) return true;
        // Asked once a run; a refusal is not asked about again behind the DJ's back.
        if (c instanceof Activity && !askedOnce) {
            askedOnce = true;
            final Activity a = (Activity) c;
            final String[] ask = missing.toArray(new String[0]);
            main.post(() -> a.requestPermissions(ask, ASK));
        }
        return false;
    }

    private static BluetoothAdapter adapter(Context c) {
        BluetoothManager m = (BluetoothManager) c.getSystemService(Context.BLUETOOTH_SERVICE);
        return m == null ? null : m.getAdapter();
    }

    /** Looks for Bluetooth MIDI devices nearby for `ms` milliseconds. */
    public static synchronized int scan(Context c, int ms) {
        try {
            BluetoothAdapter a = adapter(c);
            if (a == null || !a.isEnabled()) return OFF;
            if (!permitted(c)) return ASKED;
            if (scanning) return STARTED;
            scanner = a.getBluetoothLeScanner();
            if (scanner == null) return OFF;
            callback = new ScanCallback() {
                @Override
                public void onScanResult(int type, ScanResult r) {
                    note(r);
                }

                @Override
                public void onBatchScanResults(List<ScanResult> rs) {
                    for (ScanResult r : rs) note(r);
                }

                @Override
                public void onScanFailed(int code) {
                    failure = code;
                    scanning = false;
                }
            };
            List<ScanFilter> filters = new ArrayList<>();
            filters.add(new ScanFilter.Builder().setServiceUuid(ParcelUuid.fromString(MIDI)).build());
            ScanSettings settings =
                    new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build();
            failure = 0;
            scanner.startScan(filters, settings, callback);
            scanning = true;
            main.postDelayed(Gear::stop, Math.max(1000, ms));
            return STARTED;
        } catch (SecurityException | IllegalStateException e) {
            scanning = false;
            return FAILED;
        }
    }

    private static void note(ScanResult r) {
        BluetoothDevice d = r.getDevice();
        if (d == null) return;
        String name = null;
        if (r.getScanRecord() != null) name = r.getScanRecord().getDeviceName();
        try {
            if (name == null) name = d.getName();
        } catch (SecurityException e) {
            // Named by its address then.
        }
        heard.put(d.getAddress(), name == null ? d.getAddress() : name);
    }

    public static synchronized void stop() {
        if (!scanning) return;
        scanning = false;
        try {
            if (scanner != null && callback != null) scanner.stopScan(callback);
        } catch (SecurityException | IllegalStateException e) {
            // Bluetooth went off meanwhile: nothing left to stop.
        }
    }

    /** The code the last scan failed with; 0 when none did. */
    public static int failure() {
        return failure;
    }

    public static boolean scanning() {
        return scanning;
    }

    /** What answered the scans: "address\tname" each. */
    public static String[] found() {
        synchronized (heard) {
            List<String> out = new ArrayList<>();
            for (Map.Entry<String, String> e : heard.entrySet()) out.add(e.getKey() + "\t" + e.getValue());
            return out.toArray(new String[0]);
        }
    }

    /** The device at `address`, to hand to the MIDI service; null without Bluetooth. */
    public static BluetoothDevice device(Context c, String address) {
        try {
            BluetoothAdapter a = adapter(c);
            return a == null ? null : a.getRemoteDevice(address);
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    /** Forgets that the permissions were asked for, so a Refresh asks again. */
    public static synchronized void forget() {
        askedOnce = false;
    }
}
