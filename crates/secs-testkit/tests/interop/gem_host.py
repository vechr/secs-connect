"""A GEM host built on an independent open-source Python SECS/GEM library (see
requirements.txt), for tests/interop.rs. A test-time peer only; nothing from it is linked
into this crate.

    python gem_host.py <port>

Connects (active, device id 0) to the simulated equipment on <port>, waits until
communicating, then sends one request per line of STEPS. Each reply is decoded by the
library against its own definition of the message, so a reply whose structure differs from
the standard fails here, not in our own code. Prints one JSON line per step:

    {"step": "S1F3", "function": 4, "value": ...}            decoded reply
    {"step": "S1F3", "error": "..."}                         no reply, or not decodable

then READY, and from then on one JSON line per message the equipment sends (event, alarm,
terminal). Stops on "quit" on stdin.
"""

import json
import logging
import sys

import secsgem.common
import secsgem.gem
import secsgem.hsms
import secsgem.secs

STEPS = [
    ("S1F1", 1, 1, None),
    ("S1F3", 1, 3, [1001, 1002]),
    ("S1F11", 1, 11, [1001]),
    ("S1F21", 1, 21, []),
    ("S1F23", 1, 23, [5001]),
    ("S2F13", 2, 13, [4001]),
    ("S2F15", 2, 15, [{"ECID": 4001, "ECV": secsgem.secs.variables.U2(200)}]),
    # (S2F31 is not defined in this library, so the clock is only read.)
    ("S2F17", 2, 17, None),
    ("S2F29", 2, 29, [4001]),
    ("S2F33", 2, 33, {"DATAID": 0, "DATA": [{"RPTID": 100, "VID": [3001, 1001]}]}),
    ("S2F33 again", 2, 33, {"DATAID": 0, "DATA": [{"RPTID": 100, "VID": [3001]}]}),
    ("S2F35", 2, 35, {"DATAID": 0, "DATA": [{"CEID": 5001, "RPTID": [100]}]}),
    ("S2F37", 2, 37, {"CEED": True, "CEID": [5001]}),
    ("S2F41", 2, 41, {"RCMD": "START", "PARAMS": [{"CPNAME": "LOT", "CPVAL": "L1"}]}),
    ("S5F3", 5, 3, {"ALED": 128, "ALID": 7001}),
    ("S5F5", 5, 5, [7001, 7002]),
    ("S5F7", 5, 7, None),
    ("S6F15", 6, 15, 5001),
    ("S6F19", 6, 19, 100),
    ("S7F1", 7, 1, {"PPID": "RECIPE-B", "LENGTH": 4}),
    ("S7F3", 7, 3, {"PPID": "RECIPE-B", "PPBODY": "body"}),
    ("S7F5", 7, 5, "RECIPE-B"),
    ("S7F19", 7, 19, None),
    ("S7F17", 7, 17, ["RECIPE-B"]),
    ("S10F3", 10, 3, {"TID": 0, "TEXT": "hello"}),
    ("S1F15", 1, 15, None),
    ("S1F17", 1, 17, None),
    ("S1F3 all", 1, 3, []),
]


def emit(record):
    print(json.dumps(record, default=repr), flush=True)


def main():
    port = int(sys.argv[1])
    logging.basicConfig(level=logging.WARNING, stream=sys.stderr)
    settings = secsgem.hsms.HsmsSettings(
        address="127.0.0.1",
        port=port,
        connect_mode=secsgem.hsms.HsmsConnectMode.ACTIVE,
        device_type=secsgem.common.DeviceType.HOST,
        session_id=0,
    )
    handler = secsgem.gem.GemHostHandler(settings)
    handler.report_subscriptions[100] = [3001, 1001]

    def on_event(data):
        emit({"event": "collection", "ceid": data["ceid"].get(), "rptid": data["rptid"].get(),
              "values": [{"vid": v["dvid"], "value": v["value"]} for v in data["values"]]})

    def on_alarm(data):
        emit({"event": "alarm", "alid": data["alid"].get(), "code": data["code"].get(),
              "text": data["text"].get()})

    def on_terminal(data):
        emit({"event": "terminal", "tid": data["terminal"].get(), "text": data["text"].get()})

    handler.events.collection_event_received += on_event
    handler.events.alarm_received += on_alarm
    handler.events.terminal_received += on_terminal

    handler.enable()
    if not handler.waitfor_communicating(10):
        emit({"step": "communicating", "error": "not communicating within 10 s"})
        return
    emit({"step": "communicating", "function": 0, "value": True})

    for name, stream, function, value in STEPS:
        try:
            message = handler.stream_function(stream, function)(value)
            # E5 makes the reply to S5F3 and S10F3 optional, and this library sends them
            # without the W-bit while still waiting for a reply; ask for one explicitly.
            # (Its messages route attribute writes to their data items, hence __setattr__.)
            object.__setattr__(message, "is_reply_required", True)
            reply = handler.send_and_waitfor_response(message)
            if reply is None:
                emit({"step": name, "error": "no reply"})
                continue
            decoded = settings.streams_functions.decode(reply)
            emit({"step": name, "function": reply.header.function, "value": decoded.get()})
        except Exception as e:  # noqa: BLE001 - every failure is reported to the test
            emit({"step": name, "error": f"{type(e).__name__}: {e}"})

    print("READY", flush=True)
    for line in sys.stdin:
        if line.strip() == "quit":
            break
    handler.disable()


if __name__ == "__main__":
    main()
