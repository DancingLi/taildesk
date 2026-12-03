#!/usr/bin/env bash

set -euo pipefail

app_path=$1
identity=$2
entitlements=$3

# Self-signed certificates cannot use Apple's timestamp authority (--timestamp)
# and have TeamIdentifier=not set, requiring disable-library-validation under
# Hardened Runtime so embedded Flutter/plugin frameworks load cleanly.
is_self_signed=0
if [[ "$identity" != "-" ]]; then
  cert_pem="$(security find-certificate -c "$identity" -p 2>/dev/null || true)"
  if [[ -n "$cert_pem" ]]; then
    cert_subject="$(printf '%s\n' "$cert_pem" | openssl x509 -noout -subject 2>/dev/null | sed -E 's/^subject=[[:space:]]*//' || true)"
    cert_issuer="$(printf '%s\n' "$cert_pem" | openssl x509 -noout -issuer 2>/dev/null | sed -E 's/^issuer=[[:space:]]*//' || true)"
    if [[ -n "$cert_subject" && "$cert_subject" == "$cert_issuer" ]]; then
      is_self_signed=1
    fi
  fi
fi

sign_args=(--force --options runtime --sign "$identity")
if [[ "$identity" != "-" && "$is_self_signed" -eq 0 ]]; then
  sign_args+=(--timestamp)
fi

frameworks_path="$app_path/Contents/Frameworks"
if [[ -d "$frameworks_path" ]]; then
  while IFS= read -r -d '' code; do
    if file -b "$code" | grep -q 'Mach-O'; then
      codesign "${sign_args[@]}" "$code"
    fi
  done < <(find "$frameworks_path" -type f -print0)

  while IFS= read -r -d '' framework; do
    codesign "${sign_args[@]}" "$framework"
  done < <(find "$frameworks_path" -depth -type d -name '*.framework' -print0)
fi

service_path="$app_path/Contents/MacOS/service"
if [[ -f "$service_path" ]]; then
  codesign "${sign_args[@]}" "$service_path"
fi

# Hardened Runtime enables Library Validation, which requires embedded
# frameworks/dylibs to share a valid non-empty TeamIdentifier with the main
# executable. Ad-hoc ("-") and self-signed identities have TeamIdentifier=not set,
# so macOS dyld rejects @rpath/FlutterMacOS.framework unless
# com.apple.security.cs.disable-library-validation is explicitly granted.
need_disable_lv=0
if [[ "$identity" == "-" || "$is_self_signed" -eq 1 ]]; then
  need_disable_lv=1
elif [[ -f "$service_path" ]] && codesign -dvv "$service_path" 2>&1 | grep -q '^TeamIdentifier=not set$'; then
  need_disable_lv=1
fi

tmp_entitlements_dir=""
cleanup_tmp_entitlements() {
  if [[ -n "$tmp_entitlements_dir" ]]; then
    rm -rf "$tmp_entitlements_dir"
  fi
}
trap cleanup_tmp_entitlements EXIT

prepare_disable_lv_entitlements() {
  if [[ -z "$tmp_entitlements_dir" ]]; then
    tmp_entitlements_dir="$(mktemp -d)"
  fi
  local patched="$tmp_entitlements_dir/entitlements.plist"
  cp "$entitlements" "$patched"
  /usr/libexec/PlistBuddy -c "Delete :com.apple.security.cs.disable-library-validation" "$patched" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :com.apple.security.cs.disable-library-validation bool true" "$patched"
  plutil -lint "$patched" >/dev/null
  effective_entitlements="$patched"
}

effective_entitlements="$entitlements"
if [[ "$need_disable_lv" -eq 1 ]]; then
  prepare_disable_lv_entitlements
fi

codesign "${sign_args[@]}" --generate-entitlement-der \
  --entitlements "$effective_entitlements" "$app_path"

if [[ "$need_disable_lv" -eq 0 ]] && codesign -dvv "$app_path" 2>&1 | grep -q '^TeamIdentifier=not set$'; then
  need_disable_lv=1
  prepare_disable_lv_entitlements
  codesign "${sign_args[@]}" --generate-entitlement-der \
    --entitlements "$effective_entitlements" "$app_path"
fi

codesign --verify --deep --strict --verbose=2 "$app_path"

actual_entitlements=$(codesign -d --entitlements :- "$app_path" 2>/dev/null)
audio_input=$(plutil -extract 'com\.apple\.security\.device\.audio-input' raw - \
  <<<"$actual_entitlements")
if [[ "$audio_input" != "true" ]]; then
  echo "Missing com.apple.security.device.audio-input entitlement" >&2
  exit 1
fi

if [[ "$need_disable_lv" -eq 1 ]]; then
  disable_lv=$(plutil -extract 'com\.apple\.security\.cs\.disable-library-validation' raw - \
    <<<"$actual_entitlements")
  if [[ "$disable_lv" != "true" ]]; then
    echo "Missing com.apple.security.cs.disable-library-validation entitlement for non-TeamID signature" >&2
    exit 1
  fi
fi
