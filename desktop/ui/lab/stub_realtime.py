"""A lab stand-in for a Realtime voice endpoint (OpenAI GA wire), standard library only.

It accepts one WebSocket at a time, answers session.update, transcribes every committed
input as TRANSCRIPT, and speaks every response as a short tone with its text as the
transcript. Every frame it receives or sends is logged to --log as JSON lines.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import math
import socket
import struct
import threading
import time

TRANSCRIPT = "What is the capital of France?"
GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def tone(seconds: float = 0.8, rate: int = 24000) -> bytes:
    return b"".join(struct.pack("<h", int(8000 * math.sin(2 * math.pi * 440 * n / rate))) for n in range(int(seconds * rate)))


class Socket:
    def __init__(self, connection: socket.socket, log):
        self.connection = connection
        self.log = log
        self.lock = threading.Lock()

    def read_exact(self, size: int) -> bytes:
        data = b""
        while len(data) < size:
            chunk = self.connection.recv(size - len(data))
            if not chunk:
                raise ConnectionError("closed")
            data += chunk
        return data

    def receive(self) -> tuple[int, bytes]:
        first, second = self.read_exact(2)
        opcode, length = first & 0x0F, second & 0x7F
        if length == 126:
            length = struct.unpack(">H", self.read_exact(2))[0]
        elif length == 127:
            length = struct.unpack(">Q", self.read_exact(8))[0]
        mask = self.read_exact(4) if second & 0x80 else b"\0\0\0\0"
        payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(self.read_exact(length)))
        return opcode, payload

    def send_frame(self, opcode: int, payload: bytes) -> None:
        header = bytes([0x80 | opcode])
        length = len(payload)
        if length < 126:
            header += bytes([length])
        elif length < 65536:
            header += bytes([126]) + struct.pack(">H", length)
        else:
            header += bytes([127]) + struct.pack(">Q", length)
        with self.lock:
            self.connection.sendall(header + payload)

    def send(self, event: dict) -> None:
        self.log({"dir": "out", "type": event["type"]})
        self.send_frame(0x1, json.dumps(event).encode())


def handshake(connection: socket.socket) -> dict:
    request = b""
    while b"\r\n\r\n" not in request:
        chunk = connection.recv(4096)
        if not chunk:
            raise ConnectionError("closed before the upgrade")
        request += chunk
    lines = request.split(b"\r\n\r\n")[0].decode("latin-1").split("\r\n")
    headers = {name.strip().lower(): value.strip() for name, _, value in (line.partition(":") for line in lines[1:])}
    accept = base64.b64encode(hashlib.sha1((headers["sec-websocket-key"] + GUID).encode()).digest()).decode()
    connection.sendall(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                        f"Sec-WebSocket-Accept: {accept}\r\n\r\n").encode())
    return {"path": lines[0].split(" ")[1], "authorization": headers.get("authorization", ""), "cf_ray": bool(headers.get("cf-ray"))}


def serve(connection: socket.socket, write) -> None:
    upgrade = handshake(connection)
    write({"dir": "connect", "path": upgrade["path"], "bearer": upgrade["authorization"].removeprefix("Bearer "), "cf_ray": upgrade["cf_ray"]})
    ws = Socket(connection, write)
    ws.send({"type": "session.created", "session": {"type": "realtime", "id": "lab-session"}})
    audio_bytes, items, responses, pending_text = 0, 0, 0, None
    while True:
        opcode, payload = ws.receive()
        if opcode == 0x8:
            write({"dir": "close"})
            return
        if opcode == 0x9:
            ws.send_frame(0xA, payload)
            continue
        if opcode != 0x1:
            continue
        event = json.loads(payload)
        kind = event.get("type", "")
        if kind == "input_audio_buffer.append":
            audio_bytes += len(base64.b64decode(event.get("audio", "")))
            continue
        write({"dir": "in", "type": kind, "audio_bytes": audio_bytes})
        if kind == "session.update":
            ws.send({"type": "session.updated", "session": event.get("session", {})})
        elif kind == "input_audio_buffer.commit":
            items += 1
            item = f"item-{items}"
            ws.send({"type": "input_audio_buffer.committed", "item_id": item, "previous_item_id": None})
            ws.send({"type": "conversation.item.input_audio_transcription.completed", "item_id": item, "content_index": 0,
                     "transcript": TRANSCRIPT})
            audio_bytes = 0
        elif kind == "input_audio_buffer.clear":
            audio_bytes = 0
        elif kind == "conversation.item.create":
            content = (event.get("item") or {}).get("content") or [{}]
            pending_text = " ".join(part.get("text", "") for part in content).strip()
        elif kind == "response.create":
            responses += 1
            response_id = f"resp-{responses}"
            metadata = (event.get("response") or {}).get("metadata")
            text = pending_text or "Lab voice reply."
            pending_text = None
            ws.send({"type": "response.created", "response": {"id": response_id, "status": "in_progress", "metadata": metadata}})
            ws.send({"type": "response.output_audio_transcript.delta", "response_id": response_id, "delta": text})
            audio = tone()
            for start in range(0, len(audio), 9600):
                ws.send({"type": "response.output_audio.delta", "response_id": response_id,
                         "delta": base64.b64encode(audio[start:start + 9600]).decode()})
            ws.send({"type": "response.output_audio_transcript.done", "response_id": response_id, "transcript": text})
            ws.send({"type": "response.done", "response": {"id": response_id, "status": "completed", "metadata": metadata}})
            write({"dir": "spoke", "response_id": response_id, "text": text})
        elif kind == "response.cancel":
            ws.send({"type": "response.cancelled", "response_id": f"resp-{responses}"})


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8770)
    parser.add_argument("--log", required=True)
    arguments = parser.parse_args()
    lock = threading.Lock()

    def write(row: dict) -> None:
        with lock, open(arguments.log, "a", encoding="utf-8") as out:
            out.write(json.dumps(dict(row, t=round(time.time(), 3))) + "\n")

    listener = socket.create_server(("127.0.0.1", arguments.port))
    while True:
        connection, _ = listener.accept()

        def run(connection=connection) -> None:
            try:
                serve(connection, write)
            except (ConnectionError, OSError, KeyError, ValueError) as error:
                write({"dir": "error", "error": repr(error)})
            finally:
                connection.close()

        threading.Thread(target=run, daemon=True).start()


if __name__ == "__main__":
    main()
