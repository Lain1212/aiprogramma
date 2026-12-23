#!/usr/bin/env bash
# Запускает компьютер с подставной моделью и проводит телефон по всему пути.
set -euo pipefail
export PHONE_LINK="$PWD/link.txt"
rm -f "$PHONE_LINK"
cargo test --features eframe/x11 a_computer_waits_for_a_real_phone -- --ignored --nocapture > computer.log 2>&1 &
for _ in $(seq 120); do [ -s "$PHONE_LINK" ] && break; sleep 1; done
[ -s "$PHONE_LINK" ] || { tail -n 60 computer.log; exit 1; }
code=0
python3 .github/phone.py LocalPC-Agent.apk "$PHONE_LINK" || code=$?
rm -f "$PHONE_LINK"
wait || code=1
tail -n 25 computer.log
exit "$code"
