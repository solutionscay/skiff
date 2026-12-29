# Preserve the prebuilt executables and their build IDs.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}

Name: skiff-gpui
Version: %{gpui_version}
Release: 1
Summary: Skiff GPUI terminal session manager
License: MIT
URL: https://github.com/solutionscay/skiff
ExclusiveArch: x86_64
Requires: libvulkan.so.1()(64bit)

%description
Skiff GPUI manages terminal sessions with its own client and helper programs.

%install
mkdir -p "%{buildroot}/usr"
cp -a "$SKIFF_PREFIX/." "%{buildroot}/usr/"

%files
%defattr(-,root,root,-)
/usr/bin/skiff-gpui
/usr/lib/skiff-gpui
/usr/share/applications/skiff-gpui.desktop
/usr/share/icons/hicolor/*/apps/skiff-gpui.png
/usr/share/doc/skiff-gpui
