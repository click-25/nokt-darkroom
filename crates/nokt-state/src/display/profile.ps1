# The adapter name comes from winit. Pass it as data only.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class NoktDisplay {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct Device {
        public int size;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string name;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string description;
        public int flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string id;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string key;
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern bool EnumDisplayDevices(string adapter, int index, ref Device device, int flags);
    [DllImport("mscms.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern bool WcsGetUsePerUserProfiles(string device, int deviceClass, out bool perUser);
    [DllImport("mscms.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern bool WcsGetDefaultColorProfile(int scope, string device, int type, int subtype, int id, int bytes, StringBuilder path);
    public static string Profile(string adapter) {
        var d = new Device();
        d.size = Marshal.SizeOf(d);
        for (int i=0; EnumDisplayDevices(adapter, i, ref d, 0); ++i) {
            if ((d.flags & 1)==0) continue;
            bool personal;
            int scope = WcsGetUsePerUserProfiles(d.key, 0x6d6e7472, out personal) && personal ? 1 : 0;
            var filename = new StringBuilder(32768);
            if (WcsGetDefaultColorProfile(scope, d.key, 0, 4, 0, 65536, filename))
                return filename.ToString();
        }
        return null;
    }
}
"@
$name = [NoktDisplay]::Profile($env:NOKT_SCREEN)
if ($name) {
    if ([IO.Path]::IsPathRooted($name)) { $name }
    else { Join-Path ([Environment]::SystemDirectory) ('spool\drivers\color\' + $name) }
}
