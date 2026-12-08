// CUSTOM BRANDING: this build's BR version and build number, sent in the
// heartbeat so the portal shows the real build and the API can ask an old one
// to update (hbbs_http/remote_update.rs).
//
// BR_VERSION is the build date in Brasília time, "YYYY.MM.DD", the same value
// the UI has in flutter/lib/build_info.dart (kBrVersion). BR_BUILD is the N of
// 1.4.9.N, the workflow's run number. Both empty here and in local builds.
// The CI rewrites this file in flutter-build.yml, next to the kBrVersion stamp.
pub const BR_VERSION: &str = "";
pub const BR_BUILD: &str = "";
