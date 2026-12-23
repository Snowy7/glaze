using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Security.Principal;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Glaze {
    internal static class Installer {
        internal static string Extract(string work) {
            using (var data = Assembly.GetExecutingAssembly().GetManifestResourceStream("Glaze.pack"))
            using (var zip = new ZipArchive(new MemoryStream(Pack.Read(data)), ZipArchiveMode.Read)) {
                zip.ExtractToDirectory(work);
            }
            return Path.Combine(work, "Glaze-" + SetupWindow.VersionName + "-windows-x64");
        }

        static void Install(string root) { Script(root, "install.ps1", ""); }

        static void Script(string root, string name, string options) {
            var shell = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            // Only the message reaches the person, without PowerShell's position and category lines.
            var info = new ProcessStartInfo(shell, "-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"try { & '" +
                Path.Combine(root, name).Replace("'", "''") +
                "'" + options + "; exit 0 } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }\"") {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = root,
                RedirectStandardError = true, RedirectStandardOutput = true
            };
            using (var child = Process.Start(info)) {
                var output = child.StandardOutput.ReadToEndAsync();
                var errors = child.StandardError.ReadToEndAsync();
                child.WaitForExit();
                string error = errors.Result.Trim();
                if (child.ExitCode != 0) {
                    if (error.Length == 0) error = output.Result.Trim();
                    if (error.Length > 1200) error = error.Substring(0, 1200);
                    throw new InvalidOperationException("Setup could not finish.\n\n" + error);
                }
            }
        }

        public static int Run(SetupWindow window, string[] args) {
            if (new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new InvalidOperationException("Run Glaze Setup as your regular Windows user.");
            string folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                         "Programs", "Glaze");
            bool upgrade = File.Exists(Path.Combine(folder, "glaze-install.json"));
            window.Text = "Glaze Setup";
            Welcome(window, folder, upgrade);
            if (!upgrade) window.Offer("Try it first", () => Try(window, folder));
            // The updater already asked.
            if (upgrade && Array.IndexOf(args, "--update") >= 0) window.Shown += delegate { window.Begin(() => Start(window, folder)); };
            Application.Run(window);
            return 0;
        }

        static void Welcome(SetupWindow window, string folder, bool upgrade) {
            window.Stage(upgrade ? "Update Glaze" : "Install Glaze",
                upgrade ? "Setup closes Glaze's apps, updates, and starts everything again. Your settings stay as they are."
                        : "Install Glaze for your Windows account. Glaze will start at sign-in. Setup opens automatically so you can choose your desktop.",
                folder, upgrade ? "Update" : "Install", () => Start(window, folder));
        }

        static async Task Start(SetupWindow window, string folder) {
            var apps = new OpenApps(folder);
            string open = apps.Names();
            if (open.Length != 0) {
                window.Report("Closing " + open + "...");
                open = await Task.Run(() => apps.Close(4000));
                if (open.Length != 0) { Wait(window, folder, apps, open); return; }
            }
            await Unpack(window, folder);
        }

        /// An app asks about unsaved work or is still copying. The update goes on by itself once it
        /// is closed.
        static void Wait(SetupWindow window, string folder, OpenApps apps, string open) {
            var clock = new System.Windows.Forms.Timer { Interval = 500 };
            Action next = delegate {
                clock.Stop();
                Welcome(window, folder, true);
                window.Begin(() => Unpack(window, folder));
            };
            bool many = open.Contains(" and ");
            window.Stage("Still something open",
                open + (many ? " are" : " is") + " still open, maybe with something to save or files to finish copying. Answer there: once " +
                (many ? "they are" : "it is") + " closed, the update goes on by itself.",
                "", "Show " + (many ? "them" : "it"), delegate {
                    clock.Stop();
                    string left = apps.Names();
                    if (left.Length == 0) next();
                    else Wait(window, folder, apps, left);
                    return Task.FromResult(0);
                });
            // Loses what isn't saved.
            window.Offer("Close anyway", async delegate {
                clock.Stop();
                string left = await Task.Run(() => apps.End());
                if (left.Length == 0) { next(); return; }
                clock.Start();
                throw new InvalidOperationException("Windows doesn't let Setup close " + left + ", because it runs as administrator. " +
                    "Close it yourself, and the update goes on by itself.");
            });
            clock.Tick += delegate { if (apps.Ask().Length == 0) next(); };
            window.FormClosed += delegate { clock.Stop(); };
            clock.Start();
            apps.Show();
        }

        static async Task Unpack(SetupWindow window, string folder) {
            string work = WorkFolder();
            try {
                window.Report("Unpacking Glaze...");
                await Finish(window, folder, await Task.Run(() => Extract(work)));
            } finally { Delete(work); }
        }

        static async Task Finish(SetupWindow window, string folder, string root) {
            window.Report("Checking files, installing Glaze and preparing widgets...");
            await Task.Run(() => Install(root));
            window.Stage("Glaze is ready", "Opening Glaze Studio.", folder, "Done", null);
            window.Close();
        }

        static string WorkFolder() {
            return Path.Combine(Path.GetTempPath(), "GlazeSetup-" + Guid.NewGuid().ToString("N"));
        }

        static void Delete(string work) {
            try { if (Directory.Exists(work)) Directory.Delete(work, true); }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }

        /// Runs Glaze from the unpacked folder for a while. try.ps1 starts it and puts everything back.
        static async Task Try(SetupWindow window, string folder) {
            string work = WorkFolder(), root;
            try {
                window.Report("Unpacking Glaze...");
                root = await Task.Run(() => Extract(work));
                window.Report("Starting Glaze...");
                await Task.Run(() => Script(root, "try.ps1", ""));
            } catch { Delete(work); throw; }

            var end = DateTime.UtcNow.AddMinutes(15);
            var clock = new System.Windows.Forms.Timer { Interval = 1000 };
            Func<string, Task> close = async options => {
                clock.Stop();
                window.Report("Putting your desktop back...");
                string left = await Task.Run(() => new OpenApps(Path.Combine(root, "payload")).Close(10000));
                if (left.Length != 0)
                    throw new InvalidOperationException("Still open: " + left + ".\n\nIt may be asking about unsaved work. Finish there and close it, then try again.");
                await Task.Run(() => Script(root, "try.ps1", options));
            };
            Func<Task> stop = async delegate {
                await close(" -End");
                window.Stage("Your desktop is back", "Glaze is closed, and this PC is as it was before.", "", "Install", () => Start(window, folder));
                window.Offer("Try it again", () => Try(window, folder));
                window.BeforeClosing("Close", null);
            };
            window.Stage("You are trying Glaze", "Glaze runs from a temporary folder. When the time is up, or when you choose Stop, your desktop is as it was " +
                "and what you made in Glaze is deleted. Keep it to install Glaze with everything you set up.",
                "", "Keep Glaze", async delegate {
                    await close(" -End -Keep");
                    await Finish(window, folder, root);
                    Delete(work);
                });
            window.BeforeClosing("Stop", stop);
            EventHandler tick = delegate {
                var left = end - DateTime.UtcNow;
                if (left > TimeSpan.Zero) { window.Report(string.Format("{0}:{1:00} left", (int)left.TotalMinutes, left.Seconds)); return; }
                clock.Stop();
                window.Begin(stop);
            };
            clock.Tick += tick;
            tick(null, null);
            clock.Start();
        }
    }
}
