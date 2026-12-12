#!/bin/sh
# git credential helper for GitHub that keeps the token in the environment.
#
# git calls this with "get" on stdin; we print the username/password. The token
# never touches disk: it is read from GH_TOKEN (or GITHUB_TOKEN) at call time.
#
# Installed by docker/entrypoint.sh as credential.https://github.com.helper.
case "${1:-get}" in
    get)
        token="${GH_TOKEN:-${GITHUB_TOKEN:-}}"
        if [ -n "$token" ]; then
            printf 'username=x-access-token\n'
            printf 'password=%s\n' "$token"
        fi
        ;;
    store|erase)
        # Nothing to persist: the token lives in the environment only.
        ;;
esac
exit 0
