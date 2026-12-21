package app.djsugar;

import android.Manifest;
import android.app.Activity;
import android.app.PendingIntent;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.hardware.usb.UsbConstants;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbDeviceConnection;
import android.hardware.usb.UsbEndpoint;
import android.hardware.usb.UsbInterface;
import android.hardware.usb.UsbManager;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelUuid;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Controllers the app reaches through Java: Bluetooth MIDI devices found by scanning (not only those paired in the
 * system's settings), and USB HID controllers, which Android lets an app open only through its USB manager.
 * Called from Rust on its own threads; every method is static and safe to call from any thread.
 */
public final class Gear {
    private Gear() {}

    private static final String MIDI = "03b80e5a-ede8-4b33-a751-6ce34ec4c700";
    private static final int ASK = 7;
    private static final String GRANT = "app.djsugar.USB_GRANT";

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

    // USB HID.

    private static final class Open {
        UsbDeviceConnection link;
        UsbInterface face;
        UsbEndpoint in, out;
    }

    private static final Map<Integer, Open> open = new HashMap<>();
    private static final Set<String> asked = new HashSet<>();
    private static int next = 1;

    private static UsbManager usb(Context c) {
        return (UsbManager) c.getSystemService(Context.USB_SERVICE);
    }

    /** Each HID interface of each USB device: "name\tvendor\tproduct\tinterface\tproduct name\tserial". */
    public static String[] hid(Context c) {
        List<String> out = new ArrayList<>();
        UsbManager m = usb(c);
        if (m == null) return new String[0];
        for (UsbDevice d : m.getDeviceList().values()) {
            String product = d.getProductName(), serial = "";
            try {
                if (m.hasPermission(d) && d.getSerialNumber() != null) serial = d.getSerialNumber();
            } catch (SecurityException e) {
                // Read only once the user allows the device.
            }
            for (int i = 0; i < d.getInterfaceCount(); i++) {
                UsbInterface f = d.getInterface(i);
                if (f.getInterfaceClass() != UsbConstants.USB_CLASS_HID) continue;
                out.add(d.getDeviceName() + "\t" + d.getVendorId() + "\t" + d.getProductId() + "\t" + f.getId()
                        + "\t" + (product == null ? "" : product) + "\t" + serial);
            }
        }
        return out.toArray(new String[0]);
    }

    /** Forgets which devices were asked for, so a Refresh asks again. */
    public static synchronized void forget() {
        askedOnce = false;
        asked.clear();
    }

    /**
     * Opens the HID interface `face` of the device called `name`: its handle, -1 when it cannot be opened, -2 while
     * the user is being asked to allow it (asked once until {@link #forget}).
     */
    public static synchronized int openHid(Context c, String name, int face) {
        UsbManager m = usb(c);
        if (m == null) return -1;
        UsbDevice d = m.getDeviceList().get(name);
        if (d == null) return -1;
        if (!m.hasPermission(d)) {
            if (asked.add(name)) {
                Intent grant = new Intent(GRANT).setPackage(c.getPackageName());
                m.requestPermission(d, PendingIntent.getBroadcast(c, 0, grant, PendingIntent.FLAG_MUTABLE));
            }
            return -2;
        }
        UsbInterface f = null;
        for (int i = 0; i < d.getInterfaceCount(); i++) {
            if (d.getInterface(i).getId() == face && d.getInterface(i).getInterfaceClass() == UsbConstants.USB_CLASS_HID) {
                f = d.getInterface(i);
                break;
            }
        }
        if (f == null) return -1;
        UsbDeviceConnection link = m.openDevice(d);
        if (link == null) return -1;
        if (!link.claimInterface(f, true)) {
            link.close();
            return -1;
        }
        Open o = new Open();
        o.link = link;
        o.face = f;
        for (int i = 0; i < f.getEndpointCount(); i++) {
            UsbEndpoint e = f.getEndpoint(i);
            if (e.getType() != UsbConstants.USB_ENDPOINT_XFER_INT) continue;
            if (e.getDirection() == UsbConstants.USB_DIR_IN) {
                if (o.in == null) o.in = e;
            } else if (o.out == null) {
                o.out = e;
            }
        }
        if (o.in == null) {
            link.releaseInterface(f);
            link.close();
            return -1;
        }
        int h = next++;
        open.put(h, o);
        return h;
    }

    private static synchronized Open get(int h) {
        return open.get(h);
    }

    /** Waits up to `ms` for an input report: empty when none came, null when the device is gone. */
    public static byte[] read(int h, int ms) {
        Open o = get(h);
        if (o == null) return null;
        byte[] buf = new byte[Math.max(64, o.in.getMaxPacketSize())];
        int n = o.link.bulkTransfer(o.in, buf, buf.length, Math.max(1, ms));
        if (n < 0) return new byte[0];
        byte[] got = new byte[n];
        System.arraycopy(buf, 0, got, 0, n);
        return got;
    }

    /** Whether the device is still attached; a read timing out looks like a read of nothing. */
    public static boolean attached(Context c, int h) {
        Open o = get(h);
        UsbManager m = usb(c);
        if (o == null || m == null) return false;
        for (UsbDevice d : m.getDeviceList().values()) {
            for (int i = 0; i < d.getInterfaceCount(); i++) if (d.getInterface(i).equals(o.face)) return true;
        }
        return false;
    }

    private static byte[] body(byte[] report) {
        if (report.length == 0 || report[0] != 0) return report;
        byte[] b = new byte[report.length - 1];
        System.arraycopy(report, 1, b, 0, b.length);
        return b;
    }

    /** Sends an output report starting with its report ID (0 when the device does not number them). */
    public static boolean write(int h, byte[] report) {
        Open o = get(h);
        if (o == null || report.length == 0) return false;
        byte[] b = body(report);
        if (o.out != null) return o.link.bulkTransfer(o.out, b, b.length, 1000) >= 0;
        return set(o, 2, report[0] & 0xff, b);
    }

    /** Sends a feature report starting with its report ID. */
    public static boolean feature(int h, byte[] report) {
        Open o = get(h);
        if (o == null || report.length == 0) return false;
        return set(o, 3, report[0] & 0xff, body(report));
    }

    private static boolean set(Open o, int type, int id, byte[] b) {
        return o.link.controlTransfer(0x21, 0x09, type << 8 | id, o.face.getId(), b, b.length, 1000) >= 0;
    }

    /** Asks for an input (1) or feature (3) report; its data without the report ID, null when refused. */
    public static byte[] report(int h, int type, int id) {
        Open o = get(h);
        if (o == null) return null;
        byte[] buf = new byte[256];
        int n = o.link.controlTransfer(0xA1, 0x01, type << 8 | id, o.face.getId(), buf, buf.length, 1000);
        int skip = id != 0 && n > 0 && (buf[0] & 0xff) == id ? 1 : 0;
        if (n - skip <= 0) return null;
        byte[] got = new byte[n - skip];
        System.arraycopy(buf, skip, got, 0, got.length);
        return got;
    }

    public static synchronized void close(int h) {
        Open o = open.remove(h);
        if (o == null) return;
        o.link.releaseInterface(o.face);
        o.link.close();
    }
}
