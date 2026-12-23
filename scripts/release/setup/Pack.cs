using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;

namespace Glaze {
    // LZMS, which Windows has had built in since Windows 8: programs take half of what they
    // take in a zip, and Setup carries no code to unpack them. build.ps1 packs, Setup unpacks.
    public static class Pack {
        const uint Lzms = 5;
        const int BlockSize = 1;
        const int BufferTooSmall = 122;

        [DllImport("cabinet.dll", SetLastError = true)]
        static extern bool CreateCompressor(uint algorithm, IntPtr allocation, out IntPtr handle);
        [DllImport("cabinet.dll", SetLastError = true)]
        static extern bool SetCompressorInformation(IntPtr handle, int which, ref uint value, UIntPtr size);
        [DllImport("cabinet.dll", SetLastError = true)]
        static extern bool Compress(IntPtr handle, byte[] data, UIntPtr size, byte[] output, UIntPtr room, out UIntPtr written);
        [DllImport("cabinet.dll")]
        static extern bool CloseCompressor(IntPtr handle);
        [DllImport("cabinet.dll", SetLastError = true)]
        static extern bool CreateDecompressor(uint algorithm, IntPtr allocation, out IntPtr handle);
        [DllImport("cabinet.dll", SetLastError = true)]
        static extern bool Decompress(IntPtr handle, byte[] data, UIntPtr size, byte[] output, UIntPtr room, out UIntPtr written);
        [DllImport("cabinet.dll")]
        static extern bool CloseDecompressor(IntPtr handle);

        public static byte[] Write(byte[] data) {
            IntPtr handle;
            if (!CreateCompressor(Lzms, IntPtr.Zero, out handle)) throw new Win32Exception();
            try {
                // What repeats is found this far back; the default is 1 MB.
                uint block = 64 << 20;
                if (!SetCompressorInformation(handle, BlockSize, ref block, (UIntPtr)4)) throw new Win32Exception();
                var output = new byte[data.Length + 4096];
                UIntPtr written;
                if (!Compress(handle, data, (UIntPtr)data.Length, output, (UIntPtr)output.Length, out written))
                    throw new Win32Exception();
                Array.Resize(ref output, (int)written);
                return output;
            } finally { CloseCompressor(handle); }
        }

        public static byte[] Read(Stream packed) {
            var data = new byte[packed.Length];
            for (int at = 0; at < data.Length; ) {
                int read = packed.Read(data, at, data.Length - at);
                if (read == 0) throw new EndOfStreamException();
                at += read;
            }
            IntPtr handle;
            if (!CreateDecompressor(Lzms, IntPtr.Zero, out handle)) throw new Win32Exception();
            try {
                // Asked without room, it says how much it needs.
                UIntPtr size;
                if (!Decompress(handle, data, (UIntPtr)data.Length, null, UIntPtr.Zero, out size) &&
                    Marshal.GetLastWin32Error() != BufferTooSmall) throw new Win32Exception();
                var output = new byte[(int)size];
                if (!Decompress(handle, data, (UIntPtr)data.Length, output, size, out size)) throw new Win32Exception();
                return output;
            } finally { CloseDecompressor(handle); }
        }
    }
}
