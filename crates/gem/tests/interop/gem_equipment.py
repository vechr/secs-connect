"""A GEM equipment with data values, a collection event and an alarm, built on an
independent open-source Python SECS/GEM library (see requirements.txt), for
tests/interop.rs. A test-time peer only; nothing from it is linked into this crate.

    python gem_equipment.py <port>

Listens (passive, device id 0), prints READY, then obeys one command per stdin line and
prints OK after each:

    event   trigger collection event 5001 (LotStarted: DV 3001 LotId, DV 3002 Temp)
    alarm   set alarm 7001
    clear   clear alarm 7001
    quit    stop
"""

import logging
import sys
import threading

import secsgem.common
import secsgem.gem
import secsgem.hsms
import secsgem.secs


def main():
    port = int(sys.argv[1])
    logging.basicConfig(level=logging.WARNING, stream=sys.stderr)
    settings = secsgem.hsms.HsmsSettings(
        address="127.0.0.1",
        port=port,
        connect_mode=secsgem.hsms.HsmsConnectMode.PASSIVE,
        device_type=secsgem.common.DeviceType.EQUIPMENT,
        session_id=0,
    )
    handler = secsgem.gem.GemEquipmentHandler(settings)

    lot = secsgem.gem.DataValue(3001, "LotId", secsgem.secs.variables.String, False)
    lot.value = "LOT-42"
    temp = secsgem.gem.DataValue(3002, "Temp", secsgem.secs.variables.F4, False)
    temp.value = 72.5
    handler.data_values.update({3001: lot, 3002: temp})
    handler.collection_events.update({
        5001: secsgem.gem.CollectionEvent(5001, "LotStarted", [3001, 3002]),
        5002: secsgem.gem.CollectionEvent(5002, "OverheatSet", []),
        5003: secsgem.gem.CollectionEvent(5003, "OverheatCleared", []),
    })
    handler.alarms.update({
        7001: secsgem.gem.Alarm(7001, "Overheat", "OVERHEAT", 4, 5002, 5003),
    })

    handler.enable()
    print("READY", flush=True)
    for line in sys.stdin:
        command = line.strip()
        if command == "event":
            handler.trigger_collection_events([5001])
        # This library sends S5F1 without the W-bit yet waits for an S5F2 until its own T3,
        # so set/clear run in a thread to keep the commands quick.
        elif command == "alarm":
            threading.Thread(target=handler.set_alarm, args=(7001,), daemon=True).start()
        elif command == "clear":
            threading.Thread(target=handler.clear_alarm, args=(7001,), daemon=True).start()
        elif command == "quit":
            break
        print("OK", flush=True)
    handler.disable()


if __name__ == "__main__":
    main()
