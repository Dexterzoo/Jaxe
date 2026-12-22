# =============================== Discord Rich Presence ===============================
# The launcher shows its state in Discord through Discord's own local IPC pipe (no extra files or modules).
# It works when the Discord desktop app runs on this PC. The application ID is $DiscordAppId above (the same for every
# user). The connection runs on a background thread; a Discord that is closed or opened later is found again by itself.
$compilePresence = {
    # Desktop needs System.Core for named pipes. On PowerShell 7 an explicit
    # reference list replaces the defaults, including System.IO.Pipes.
    $presenceRefs = @{}
    if ($PSVersionTable.PSEdition -eq 'Desktop') { $presenceRefs.ReferencedAssemblies = 'System.Core' }
    Add-Type @presenceRefs -ErrorAction Stop -TypeDefinition @'
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Text;
using System.Threading;

namespace jaxeLauncher {
public static class DiscordPresence {
    static readonly object Gate = new object();
    static readonly object WriteLock = new object();
    static string appId = "";
    static string activity = null;
    static long version = 1;
    static NamedPipeClientStream pipe;
    static bool ready = false;
    static Thread worker = null;
    static int lastTryTick = 0;
    static bool triedOnce = false;

    public static void Start(string id, string json) {
        if (string.IsNullOrEmpty(id)) { Disable(); return; }
        lock (Gate) {
            appId = id;
            activity = json;
            version++;
            if (worker == null || !worker.IsAlive) {
                worker = new Thread(WorkerLoop);
                worker.IsBackground = true;
                worker.Name = "Jaxe Discord Presence";
                worker.Start();
            }
            Monitor.PulseAll(Gate);
        }
    }

    public static void Disable() {
        NamedPipeClientStream p;
        lock (Gate) {
            appId = "";
            activity = null;
            version++;
            p = pipe; pipe = null; ready = false;
            Monitor.PulseAll(Gate);
        }
        if (p != null) { try { p.Dispose(); } catch { } }
    }

    static void DropPipe(NamedPipeClientStream p) {
        lock (Gate) {
            if (pipe == p) { pipe = null; ready = false; }
            Monitor.PulseAll(Gate);
        }
        if (p != null) { try { p.Dispose(); } catch { } }
    }

    static NamedPipeClientStream TryConnect() {
        for (int i = 0; i < 10; i++) {
            NamedPipeClientStream p = null;
            try {
                p = new NamedPipeClientStream(".", "discord-ipc-" + i, PipeDirection.InOut, PipeOptions.Asynchronous);
                p.Connect(200);
                if (p.IsConnected) return p;
            } catch { }
            if (p != null) { try { p.Dispose(); } catch { } }
        }
        return null;
    }

    static bool SendRaw(NamedPipeClientStream p, int op, byte[] payload) {
        lock (WriteLock) {
            try {
                byte[] head = new byte[8];
                BitConverter.GetBytes(op).CopyTo(head, 0);
                BitConverter.GetBytes(payload.Length).CopyTo(head, 4);
                p.Write(head, 0, 8);
                if (payload.Length > 0) p.Write(payload, 0, payload.Length);
                p.Flush();
                return true;
            } catch { return false; }
        }
    }

    static bool SendJson(NamedPipeClientStream p, int op, string json) {
        return SendRaw(p, op, Encoding.UTF8.GetBytes(json));
    }

    static byte[] ReadExact(Stream s, int count) {
        byte[] buf = new byte[count];
        int off = 0;
        while (off < count) {
            int n = s.Read(buf, off, count - off);
            if (n <= 0) return null;
            off += n;
        }
        return buf;
    }

    static void ReadLoop(NamedPipeClientStream p) {
        try {
            while (true) {
                byte[] hdr = ReadExact(p, 8);
                if (hdr == null) break;
                int op = BitConverter.ToInt32(hdr, 0);
                int len = BitConverter.ToInt32(hdr, 4);
                if (len < 0 || len > 1048576) break;
                byte[] data = len == 0 ? new byte[0] : ReadExact(p, len);
                if (data == null) break;
                if (op == 1) {
                    string text = Encoding.UTF8.GetString(data).Replace(" ", "");
                    if (text.IndexOf("\"evt\":\"READY\"", StringComparison.Ordinal) >= 0) {
                        lock (Gate) { if (pipe == p) { ready = true; Monitor.PulseAll(Gate); } }
                    }
                } else if (op == 3) {
                    SendRaw(p, 4, data);
                } else if (op == 2) {
                    break;
                }
            }
        } catch { }
        DropPipe(p);
    }

    static void WorkerLoop() {
        long sentVersion = 0;
        string openId = "";
        int pid = Process.GetCurrentProcess().Id;
        while (true) {
            string id;
            lock (Gate) { id = appId; }
            if (string.IsNullOrEmpty(id)) {
                openId = ""; sentVersion = 0;
                lock (Gate) { if (string.IsNullOrEmpty(appId)) Monitor.Wait(Gate, 500); }
                continue;
            }
            NamedPipeClientStream p;
            lock (Gate) { p = pipe; }
            if (p != null && openId != id) {
                // Another application ID: close the old connection so the handshake runs again.
                DropPipe(p);
                openId = ""; sentVersion = 0;
                continue;
            }
            if (p == null) {
                openId = ""; sentVersion = 0;
                int now = Environment.TickCount;
                if (triedOnce && unchecked(now - lastTryTick) < 5000) {
                    lock (Gate) { if (string.IsNullOrEmpty(appId) || pipe != null) continue; Monitor.Wait(Gate, 500); }
                    continue;
                }
                triedOnce = true; lastTryTick = now;
                NamedPipeClientStream np = TryConnect();
                if (np == null) {
                    lock (Gate) { if (pipe == null) Monitor.Wait(Gate, 500); }
                    continue;
                }
                lock (Gate) { pipe = np; ready = false; }
                Thread reader = new Thread(delegate() { ReadLoop(np); });
                reader.IsBackground = true; reader.Name = "Jaxe Discord Reader";
                reader.Start();
                openId = id;
                if (!SendJson(np, 0, "{\"v\":1,\"client_id\":\"" + id + "\"}")) { DropPipe(np); openId = ""; }
                continue;
            }
            bool isReady;
            lock (Gate) { isReady = ready && pipe == p; }
            if (!isReady) {
                lock (Gate) { if (pipe == p && !ready && !string.IsNullOrEmpty(appId)) Monitor.Wait(Gate, 250); }
                continue;
            }
            string act; long ver;
            lock (Gate) { act = activity; ver = version; }
            if (ver != sentVersion && act != null) {
                string nonce = Guid.NewGuid().ToString("N");
                string frame = "{\"cmd\":\"SET_ACTIVITY\",\"args\":{\"pid\":" + pid + ",\"activity\":" + act + "},\"nonce\":\"" + nonce + "\"}";
                if (SendJson(p, 1, frame)) { sentVersion = ver; }
                else { DropPipe(p); openId = ""; continue; }
            }
            lock (Gate) {
                if (pipe == p && version == sentVersion) Monitor.Wait(Gate, 1000);
            }
        }
    }
}
}
'@
    return $true
}
