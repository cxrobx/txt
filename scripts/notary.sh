# notary.sh: how a release script signs notarytool in. Source it, call
# `notary_init PROFILE TEAM_ID` once, then run `notary ARGS...` wherever the script
# would run `xcrun notarytool ARGS... --keychain-profile PROFILE`.
#
# A saved profile (xcrun notarytool store-credentials) lives in the data-protection
# keychain, which macOS hides while the screen is locked: a locked Mac reports "No
# Keychain password item found for profile" although the profile is there, and
# store-credentials says "validated" but saves nothing. The `secret` CLI keeps working
# when locked, so notary_init falls back to the Apple ID and app-specific password in
# the secrets APPLE_NOTARY_ID and APPLE_NOTARY_PASSWORD. Neither value is put in this
# script's environment: `secret run` hands them to one notarytool process at a time.

notary_init() { # notary_init PROFILE TEAM_ID: 0 when one way signs in; sets NOTARY_VIA
    NOTARY_PROFILE_=$1
    NOTARY_TEAM_=$2
    if [ -n "$1" ] && xcrun notarytool history --keychain-profile "$1" >/dev/null 2>&1; then
        NOTARY_VIA="the keychain profile '$1'"
        return 0
    fi
    if command -v secret >/dev/null 2>&1 \
        && secret has APPLE_NOTARY_ID >/dev/null 2>&1 \
        && secret has APPLE_NOTARY_PASSWORD >/dev/null 2>&1; then
        NOTARY_VIA="the secrets APPLE_NOTARY_ID + APPLE_NOTARY_PASSWORD"
        notary history >/dev/null 2>&1 && return 0
    fi
    NOTARY_VIA=""
    return 1
}

notary() { # notary ARGS...: xcrun notarytool ARGS..., signed in the way notary_init chose
    case "$NOTARY_VIA" in
        "the keychain profile"*) xcrun notarytool "$@" --keychain-profile "$NOTARY_PROFILE_" ;;
        "the secrets"*)
            secret run -k APPLE_NOTARY_ID -k APPLE_NOTARY_PASSWORD -- sh -c \
                'team=$1; shift; exec xcrun notarytool "$@" --apple-id "$APPLE_NOTARY_ID" --team-id "$team" --password "$APPLE_NOTARY_PASSWORD"' \
                sh "$NOTARY_TEAM_" "$@"
            ;;
        *) echo "notary: call notary_init first" >&2; return 1 ;;
    esac
}
