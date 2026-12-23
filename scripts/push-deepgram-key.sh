#!/usr/bin/env bash
# Debug builds only: hands DEEPGRAM_API_KEY from .env to the app on the connected emulator or
# phone. The key goes over stdin (never on a command line), the app encrypts it with the
# Android Keystore the next time it needs it, and deletes the file.
set -euo pipefail
cd "$(dirname "$0")/.."
sed -nE 's/^DEEPGRAM_API_KEY=//p' .env | tr -d "\r\n\"' " |
  adb shell "run-as dev.budgettracker.app sh -c 'umask 077; cat > files/deepgram.import'"
adb shell "run-as dev.budgettracker.app sh -c 'wc -c < files/deepgram.import'"
