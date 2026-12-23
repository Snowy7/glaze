using System;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;

namespace Glaze {
    internal static class Updates {
        const string Feed = "https://api.github.com/repos/Snowy7/glaze/releases?per_page=30";
        const string Downloads = "https://github.com/Snowy7/glaze/releases/download/v";
        const long MaxSetupBytes = 256L * 1024 * 1024;

        public sealed class Release {
            public string tag_name { get; set; }
            public bool draft { get; set; }
            public bool prerelease { get; set; }
            public Asset[] assets { get; set; }
        }
        public sealed class Asset {
            public string name { get; set; }
            public string state { get; set; }
            public long size { get; set; }
        }
        static string Filename(Version v) { return "GlazeSetup-" + v + "-x64.exe"; }

        // Published pre-releases are the distribution channel for 0.x builds.
        internal static Version Latest(string json, Version installed) {
            var releases = new JavaScriptSerializer().Deserialize<Release[]>(json);
            if (releases == null) return installed;
            Version newest = installed;
            foreach (var release in releases) {
                Version v;
                if (release == null || release.draft || release.assets == null || string.IsNullOrEmpty(release.tag_name)
                    || release.tag_name[0] != 'v' || !Version.TryParse(release.tag_name.Substring(1), out v)
                    || v.Build < 0 || v.Revision >= 0 || "v" + v != release.tag_name || v <= newest
                    || (installed.Major != 0 && release.prerelease)) continue;
                string name = Filename(v);
                bool setup = false, signature = false;
                foreach (Asset a in release.assets) {
                    if (a == null || a.state != "uploaded" || a.size <= 0) continue;
                    if (a.name == name && a.size <= MaxSetupBytes) setup = true;
                    if (a.name == name + ".sig" && a.size <= 2048) signature = true;
                }
                if (setup && signature) newest = v;
            }
            return newest;
        }

        // The trusted public certificate ships in the installed helper, never in the feed.
        internal static bool Verify(Stream file, Version v, byte[] signature) {
            if (file == null || v == null || signature == null || signature.Length == 0) return false;
            using (var data = Assembly.GetExecutingAssembly().GetManifestResourceStream("publisher.cer")) {
                if (data == null) return false;
                using (var reader = new BinaryReader(data))
                using (var cert = new X509Certificate2(reader.ReadBytes((int)data.Length)))
                using (var key = cert.GetRSAPublicKey())
                using (var sha = SHA256.Create()) {
                    string hash = BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "");
                    var message = Encoding.ASCII.GetBytes(Filename(v) + "\n" + hash);
                    return key.VerifyData(message, signature, HashAlgorithmName.SHA256, RSASignaturePadding.Pkcs1);
                }
            }
        }

        static HttpClient Client(long limit) {
            // The in-box compiler targets legacy Framework defaults. Use the OS
            // protocol policy for metadata and downloads, as on newer Frameworks.
            AppContext.SetSwitch("Switch.System.Net.DontEnableSystemDefaultTlsVersions", false);
            AppContext.SetSwitch("Switch.System.Net.DontEnableSchUseStrongCrypto", false);
            var client = new HttpClient { Timeout = TimeSpan.FromSeconds(20), MaxResponseContentBufferSize = limit };
            client.DefaultRequestHeaders.UserAgent.ParseAdd("Glaze/" + SetupWindow.VersionName);
            return client;
        }

        static async Task Download(SetupWindow window, Version version) {
            string url = Downloads + version + "/" + Filename(version);
            string folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                         "glaze", "updates");
            Directory.CreateDirectory(folder);
            string setup = Path.Combine(folder, Filename(version));
            string partial = setup + "." + Guid.NewGuid().ToString("N") + ".part";
            window.Report("Downloading the update from GitHub...");
            try {
                using (var client = Client(2048))
                using (var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(10))) {
                    byte[] signature = await client.GetByteArrayAsync(url + ".sig");
                    using (var response = await client.GetAsync(url, HttpCompletionOption.ResponseHeadersRead, timeout.Token))
                    using (var input = await response.EnsureSuccessStatusCode().Content.ReadAsStreamAsync())
                    using (var output = new FileStream(partial, FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None, 81920, true)) {
                        var buffer = new byte[81920];
                        int count;
                        long previous = 0, whole = (response.Content.Headers.ContentLength ?? 0) / 1048576;
                        while ((count = await input.ReadAsync(buffer, 0, buffer.Length, timeout.Token)) > 0) {
                            if (output.Length + count > MaxSetupBytes) throw new InvalidDataException("Setup download too large.");
                            await output.WriteAsync(buffer, 0, count, timeout.Token);
                            long mb = output.Length / 1048576;
                            if (mb != previous) window.Report("Downloaded " + mb + (whole > 0 ? " of " + whole : "") + " MB...");
                            previous = mb;
                        }
                        window.Report("Verifying the publisher and release...");
                        output.Position = 0;
                        if (!await Task.Run(() => Verify(output, version, signature)))
                            throw new InvalidDataException("Glaze could not verify this update. Your installation is unchanged.");
                    }
                }
                if (File.Exists(setup)) File.Replace(partial, setup, null);
                else File.Move(partial, setup);
                using (var next = Process.Start(new ProcessStartInfo(setup, "--update") { UseShellExecute = false, WorkingDirectory = folder })) {
                    started = true;
                    window.Stage("Download complete", "Setup takes it from here.", "", "Done", null);
                    // Until Setup's window is there: closing now would hand the front to another program.
                    AllowSetForegroundWindow(next.Id);
                    await Task.Run(() => {
                        try { next.WaitForInputIdle(10000); }
                        catch (InvalidOperationException) { /* It has ended already. */ }
                    });
                }
                window.Close();
            } finally {
                try { if (File.Exists(partial)) File.Delete(partial); }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }

        static bool started;

        /// The notice for a version that was put off comes back after a day.
        static string LaterFile {
            get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "glaze", "updates", "later.txt"); }
        }
        internal static bool PutOff(string file, Version version, DateTime now) {
            try { return File.Exists(file) && File.ReadAllText(file) == version.ToString() && now - File.GetLastWriteTimeUtc(file) < TimeSpan.FromDays(1); }
            catch (IOException) { return false; }
            catch (UnauthorizedAccessException) { return false; }
        }
        static void PutOff(Version version) {
            try {
                Directory.CreateDirectory(Path.GetDirectoryName(LaterFile));
                File.WriteAllText(LaterFile, version.ToString());
            } catch (IOException) { } catch (UnauthorizedAccessException) { }
        }

        /// A game, a film or a presentation fills the screen, or nobody is signed in to see it.
        static bool Busy() {
            int state;
            return SHQueryUserNotificationState(out state) == 0 && state >= 1 && state <= 4;
        }

        /// Whether this check may run. Asked for by hand while the notice is open, it brings that forward.
        static bool Claim(Mutex gate, bool owner, bool wait) {
            if (owner || !wait) return owner;
            IntPtr open = FindWindow(null, Title);
            if (open != IntPtr.Zero) {
                ShowWindow(open, 9 /* SW_RESTORE */);
                SetForegroundWindow(open);
                return false;
            }
            try { return gate.WaitOne(TimeSpan.FromSeconds(20)); }
            catch (AbandonedMutexException) { return true; }
        }

        const string Title = "Glaze updates";
        [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int state);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string type, string title);
        [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr window, int command);
        [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
        [DllImport("user32.dll")] static extern bool AllowSetForegroundWindow(int process);

        public static int Run(SetupWindow window, string[] args) {
            bool background = Array.IndexOf(args, "--background") >= 0;
            bool checkOnly = Array.IndexOf(args, "--check-only") >= 0;
            window.BackgroundNotice = background;
            bool owner;
            using (var gate = new Mutex(true, @"Local\Glaze.Update.Check", out owner)) {
                if (!Claim(gate, owner, !background && !checkOnly)) return checkOnly ? 2 : 0;
                try {
                    var current = new Version(SetupWindow.VersionName);
                    Version newest;
                    using (var client = Client(2 * 1024 * 1024)) {
                        newest = Latest(client.GetStringAsync(Feed).GetAwaiter().GetResult(), current);
                    }
                    if (checkOnly) return 0;
                    window.Text = Title;
                    if (newest == current) {
                        if (background) return 0;
                        window.Stage("You're up to date", "You have the latest available build of Glaze.", "Checked GitHub Releases.", "Done", null);
                    } else {
                        // Core asks again within the hour.
                        if (background && (Busy() || PutOff(LaterFile, newest, DateTime.UtcNow))) return 0;
                        window.Stage("Glaze " + newest + " is here",
                            "One click: Glaze downloads it from GitHub, closes its apps, updates and starts again. Your settings stay as they are.",
                            "You have " + current + ".", "Update", () => Download(window, newest));
                        window.BeforeClosing("Later", null);
                    }
                    Application.Run(window);
                    if (background && !started && window.Dismissed) PutOff(newest);
                    return 0;
                } finally {
                    gate.ReleaseMutex();
                }
            }
        }
    }
}
