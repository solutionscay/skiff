# Preserve the prebuilt executables and their build IDs.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}

Name: skiff-gpui
Version: %{gpui_version}
Release: 1
Summary: Manage coding agents and shell sessions across projects
Vendor: Solutions Cay LLC
License: MIT
URL: https://skiff.solutionscay.com/
ExclusiveArch: x86_64
Requires: libvulkan.so.1()(64bit)
# The skiff command moves from Classic, the package named skiff.
Obsoletes: skiff
Conflicts: skiff

%description
Skiff organizes terminal sessions by project and Git worktree.
Run coding agents and shells side by side in one window.

The Skiff daemon keeps sessions running when you close the window.
Open Skiff again to reconnect.

%install
mkdir -p "%{buildroot}/usr"
cp -a "$SKIFF_PREFIX/." "%{buildroot}/usr/"

%files
%defattr(-,root,root,-)
/usr/bin/skiff-gpui
/usr/bin/skiff
/usr/lib/skiff-gpui
/usr/share/applications/skiff-gpui.desktop
/usr/share/icons/hicolor/*/apps/skiff-gpui.png
/usr/share/metainfo/com.solutionscay.skiff.gpui.metainfo.xml
/usr/share/doc/skiff-gpui
