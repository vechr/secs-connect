"""A GEM equipment simulator built on an independent open-source Python SECS/GEM library
(the package imported below, 0.3.0, LGPL), for the interop test in tests/interop.rs.

It is a test-time peer only; nothing from it is linked into this crate.

    python equipment.py passive <port> <device_id>    listen; the Rust host connects
    python equipment.py active  <port> <device_id>    connect to a passive Rust host

It prints READY once started and runs until its stdin is closed.
"""

import logging
import sys

import secsgem.common
import secsgem.gem
import secsgem.hsms


def main():
    mode, port, device_id = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    logging.basicConfig(level=logging.WARNING, stream=sys.stderr)
    settings = secsgem.hsms.HsmsSettings(
        address="127.0.0.1",
        port=port,
        connect_mode=(
            secsgem.hsms.HsmsConnectMode.PASSIVE
            if mode == "passive"
            else secsgem.hsms.HsmsConnectMode.ACTIVE
        ),
        device_type=secsgem.common.DeviceType.EQUIPMENT,
        session_id=device_id,
    )
    handler = secsgem.gem.GemEquipmentHandler(settings)
    handler.enable()
    print("READY", flush=True)
    sys.stdin.read()  # until the test closes our stdin
    handler.disable()


if __name__ == "__main__":
    main()
