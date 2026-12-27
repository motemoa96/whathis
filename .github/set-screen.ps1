# Used only by the test workflow. The runner starts with a 1024x768 screen, and the settings
# window is wider than that even at 100 %, so the layout tests need a larger screen.
$ErrorActionPreference = 'Stop'
$width = 1920
$height = 1080

Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class Screen {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string DeviceName;
        public short SpecVersion, DriverVersion, Size, DriverExtra;
        public int Fields, PositionX, PositionY, Orientation, FixedOutput;
        public short Color, Duplex, YResolution, TTOption, Collate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string FormName;
        public short LogPixels;
        public int BitsPerPel, Width, Height, Flags, Frequency;
        public int ICMMethod, ICMIntent, MediaType, DitherType, Reserved1, Reserved2, PanningWidth, PanningHeight;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool EnumDisplaySettingsW(string device, int mode, ref DEVMODE settings);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int ChangeDisplaySettingsW(ref DEVMODE settings, int flags);

    static DEVMODE Now() {
        var now = new DEVMODE();
        now.Size = (short)Marshal.SizeOf(typeof(DEVMODE));
        EnumDisplaySettingsW(null, -1, ref now); // ENUM_CURRENT_SETTINGS
        return now;
    }

    public static string Current() {
        var now = Now();
        return now.Width + "x" + now.Height;
    }

    public static int Change(int width, int height) {
        var wanted = Now();
        wanted.Width = width;
        wanted.Height = height;
        wanted.Fields = 0x80000 | 0x100000; // DM_PELSWIDTH | DM_PELSHEIGHT
        return ChangeDisplaySettingsW(ref wanted, 1); // CDS_UPDATEREGISTRY
    }
}
'@

Write-Host "Screen: $([Screen]::Current())"
$result = [Screen]::Change($width, $height)
$now = [Screen]::Current()
Write-Host "Screen: $now (result $result)"
if ($now -ne "${width}x$height") { throw "The screen could not be changed to ${width}x$height." }
