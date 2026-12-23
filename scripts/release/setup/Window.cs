using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Glaze {
    internal sealed class SetupWindow : Form {
        public bool BackgroundNotice { get; set; }
        protected override bool ShowWithoutActivation { get { return BackgroundNotice; } }
        /// The person closed it, rather than Windows ending the session.
        public bool Dismissed { get; private set; }
        bool opened;
        protected override CreateParams CreateParams {
            get {
                var window = base.CreateParams;
                // Windows ignores a program that asks for this later without being in front, and what
                // started this one (the updater, the tray menu) has given its place away by now: the
                // window would open behind a browser. The `TopMost` property would take the focus.
                if (BackgroundNotice || !opened) window.ExStyle |= 0x8; // WS_EX_TOPMOST
                return window;
            }
        }
        protected override void OnShown(EventArgs e) {
            base.OnShown(e);
            opened = true;
            // Open in front, and from here on a window like any other.
            if (!BackgroundNotice) SetWindowPos(Handle, (IntPtr)(-2) /* HWND_NOTOPMOST */, 0, 0, 0, 0, 0x13 /* no size, move, activation */);
        }
        [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
        protected override void OnLoad(EventArgs e) {
            base.OnLoad(e);
            if (!BackgroundNotice) return;
            // Where notifications are, not in the middle of what the person is doing.
            var area = Screen.PrimaryScreen.WorkingArea;
            Location = new Point(area.Right - Width - 16, area.Bottom - Height - 16);
        }

        internal static readonly string VersionName = Assembly.GetExecutingAssembly().GetName().Version.ToString(3);
        readonly Label title = new Label(), description = new Label(), status = new Label();
        readonly Button action = new Button(), cancel = new Button(), other = new Button();
        readonly ProgressBar progress = new ProgressBar();
        bool busy;
        Func<Task> next, instead, closing;

        public SetupWindow() {
            AutoScaleDimensions = new SizeF(96, 96);
            AutoScaleMode = AutoScaleMode.Dpi;
            ClientSize = new Size(510, 344);
            StartPosition = FormStartPosition.CenterScreen;
            FormBorderStyle = FormBorderStyle.FixedSingle;
            MaximizeBox = false;
            BackColor = Color.FromArgb(24, 25, 29);
            ForeColor = Color.White;
            Font = new Font("Segoe UI", 10);
            Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            Controls.Add(new PictureBox { Image = Icon.ToBitmap(), SizeMode = PictureBoxSizeMode.Zoom, Bounds = new Rectangle(32, 27, 36, 36) });
            AddLabel(new Label { Text = "Glaze", Font = new Font("Segoe UI Semibold", 14) }, 79, 31, 200, 30);
            AddLabel(new Label { Text = "Windows x64    /    " + VersionName, TextAlign = ContentAlignment.MiddleRight }, 250, 30, 226, 30);
            title.Font = new Font("Segoe UI Semibold", 18);
            AddLabel(title, 29, 85, 450, 42);
            AddLabel(description, 31, 133, 448, 74);
            description.ForeColor = Color.FromArgb(207, 211, 222);
            AddLabel(status, 31, 210, 448, 45);
            status.ForeColor = Color.FromArgb(169, 185, 216);
            progress.Bounds = new Rectangle(34, 257, 442, 5);
            progress.Style = ProgressBarStyle.Marquee;
            progress.Visible = false;
            Controls.Add(progress);
            AddButton(cancel, 191, 123, Color.FromArgb(54, 56, 64), Color.White);
            AddButton(action, 324, 152, Color.FromArgb(192, 212, 255), Color.FromArgb(19, 30, 54));
            AddButton(other, 34, 128, Color.FromArgb(54, 56, 64), Color.White);
            cancel.Click += delegate { Close(); };
            CancelButton = cancel;
            FormClosing += (s, e) => {
                if (e.CloseReason != CloseReason.UserClosing) return;
                e.Cancel = busy || closing != null;
                Dismissed = !e.Cancel;
                if (closing != null) Begin(closing);
            };
            action.Click += delegate { if (next == null) Close(); else Begin(next); };
            other.Click += delegate { Begin(instead); };
        }
        /// Runs one step, unless another is under way, and shows what went wrong.
        public async void Begin(Func<Task> step) {
            if (busy) return;
            Busy(true);
            try { await step(); }
            catch (Exception ex) {
                Busy(false);
                MessageBox.Show(this, ex.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error);
                status.Text = "Please check the message and try again.";
            }
        }

        void AddLabel(Label l, int x, int y, int width, int height) {
            l.Bounds = new Rectangle(x, y, width, height);
            Controls.Add(l);
        }
        void AddButton(Button b, int x, int width, Color bg, Color fg) {
            b.Bounds = new Rectangle(x, 279, width, 38);
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderSize = 0;
            b.BackColor = bg;
            b.ForeColor = fg;
            Controls.Add(b);
        }
        void Busy(bool value) {
            busy = value;
            progress.Visible = value;
            action.Enabled = cancel.Enabled = other.Enabled = !value;
        }
        public void Stage(string heading, string body, string detail, string button, Func<Task> onClick) {
            Busy(false);
            next = onClick;
            title.Text = heading;
            description.Text = body;
            status.Text = detail;
            action.Text = button;
            cancel.Visible = onClick != null;
            cancel.Text = "Cancel";
            other.Visible = false;
            closing = null;
            AcceptButton = onClick == null ? action : null;
        }
        /// One more choice at this stage.
        public void Offer(string button, Func<Task> onClick) {
            instead = onClick;
            other.Text = button;
            other.Visible = true;
        }
        /// The name of the button that closes the window, and what has to happen first, if anything.
        public void BeforeClosing(string button, Func<Task> step) {
            closing = step;
            cancel.Text = button;
        }
        public void Report(string message) { status.Text = message; }

        [STAThread]
        static int Main(string[] args) {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            try {
                using (var window = new SetupWindow()) {
#if UPDATER
                    return Updates.Run(window, args);
#else
                    return Installer.Run(window, args);
#endif
                }
            } catch (Exception e) {
                if (Array.IndexOf(args, "--background") < 0)
                    MessageBox.Show(e.Message, "Glaze", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return 1;
            }
        }
    }
}
