# Cargo's release profile already strips debug info.
%global debug_package %{nil}

Name:           flick
Version:        %{flick_version}
Release:        1%{?dist}
Summary:        Media player and library for videos, music, streams, and torrents
License:        MIT AND Apache-2.0 AND ISC AND OFL-1.1
URL:            https://github.com/MohtashamMurshid/flick

BuildRequires:  desktop-file-utils
Requires:       hicolor-icon-theme
# These libraries are loaded at runtime, so RPM's ELF scanner won't find them.
Requires:       mpv-libs%{?_isa}
Requires:       libdvdnav%{?_isa}
Requires:       libbluray%{?_isa}
Requires:       libglvnd-egl%{?_isa}
Requires:       vulkan-loader%{?_isa}
Requires:       fontconfig%{?_isa}
Requires:       libwayland-client%{?_isa}
Requires:       libwayland-cursor%{?_isa}
Suggests:       /usr/bin/ffmpeg
Suggests:       libbluray-bdj

%description
Flick plays local files, network streams, and torrents through libmpv,
with a media library, casting, and a phone remote.

%install
install -Dm755 "%{flick_binary}" "%{buildroot}%{_bindir}/flick"
install -Dm644 "%{_sourcedir}/packaging/linux/flick.desktop" "%{buildroot}%{_datadir}/applications/flick.desktop"
install -Dm644 "%{_sourcedir}/packaging/linux/flick.xml" "%{buildroot}%{_datadir}/mime/packages/flick.xml"
install -Dm644 "%{_sourcedir}/packages/brand/flick-app-icon.svg" "%{buildroot}%{_datadir}/icons/hicolor/scalable/apps/flick.svg"
install -Dm644 "%{_sourcedir}/LICENSE" "%{buildroot}%{_licensedir}/flick/LICENSE"
install -m644 "%{_sourcedir}/THIRD_PARTY_NOTICES.md" "%{buildroot}%{_licensedir}/flick/"
install -m644 "%{_sourcedir}/packages/brand/fonts/"*OFL.txt "%{buildroot}%{_licensedir}/flick/"
install -m644 "%{_sourcedir}/apps/desktop/assets/icons/LICENSE" "%{buildroot}%{_licensedir}/flick/Hugeicons-LICENSE"
install -m644 "%{_sourcedir}/apps/desktop/assets/icons/lucide/LICENSE" "%{buildroot}%{_licensedir}/flick/Lucide-LICENSE"
install -m644 "%{_sourcedir}/apps/desktop/assets/icons/phosphor/LICENSE" "%{buildroot}%{_licensedir}/flick/Phosphor-LICENSE"
install -m644 "%{_sourcedir}/apps/desktop/assets/icons/posthog/LICENSE" "%{buildroot}%{_licensedir}/flick/PostHog-Icons-LICENSE"
desktop-file-validate "%{buildroot}%{_datadir}/applications/flick.desktop"

%files
%{_bindir}/flick
%{_datadir}/applications/flick.desktop
%{_datadir}/mime/packages/flick.xml
%{_datadir}/icons/hicolor/scalable/apps/flick.svg
%license %{_licensedir}/flick/
