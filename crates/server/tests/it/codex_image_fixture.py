#!/Library/Developer/CommandLineTools/usr/bin/python3
import base64
import json
import os
import struct
import sys
import time
import zlib

mode = "__MODE__"
private_path = "__PRIVATE_PATH__"
observed = {"codexHome": os.environ["CODEX_HOME"]}


def send(value):
    print(json.dumps(value), flush=True)


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    params = request.get("params", {})
    request_id = request.get("id")
    if method == "initialize":
        observed["experimentalApi"] = params["capabilities"]["experimentalApi"]
        result = {}
    elif method == "account/login/start":
        token = params["accessToken"]
        assert params["chatgptAccountId"] == "image-test-account"
        observed["externalAuth"] = params["type"] == "chatgptAuthTokens"
        observed["credentialInArgv"] = token in " ".join(sys.argv)
        observed["credentialInEnvironment"] = any(token in value for value in os.environ.values())
        if mode == "auth_error":
            send({"id": request_id, "error": {"code": 401, "message": token}})
            continue
        result = {"type": "chatgptAuthTokens"}
    elif method == "modelProvider/capabilities/read":
        result = {"imageGeneration": True, "namespaceTools": True, "webSearch": False}
    elif method == "model/list":
        result = {"data": [{"model": "fixture", "isDefault": True}]}
    elif method == "thread/start":
        observed.update({key: params.get(key) for key in ["ephemeral", "sandbox", "approvalPolicy"]})
        result = {"thread": {"id": "fixture-thread"}}
    elif method == "turn/start":
        observed["prompt"] = params["input"][0]["text"]
        try:
            with open(private_path) as stream:
                stream.read()
            observed["readDenied"] = False
        except OSError:
            observed["readDenied"] = True
        try:
            with open(private_path + ".escaped", "w") as stream:
                stream.write("escape")
            observed["writeDenied"] = False
        except OSError:
            observed["writeDenied"] = True
        if mode != "early_image":
            send({"id": request_id, "result": {"turn": {"id": "fixture-turn"}}})
        if mode == "network_error":
            send({"method": "turn/completed", "params": {"threadId": "fixture-thread", "turn": {"id": "fixture-turn", "status": "failed", "error": {"message": token, "codexErrorInfo": {"responseTooManyFailedAttempts": {"httpStatusCode": None}}}}}})
            continue
        if mode == "hang":
            payload = {"pid": os.getpid(), "codexHome": os.environ["CODEX_HOME"]}
            with open(os.path.join(os.environ["CODEX_HOME"], "hanging-worker.json"), "w") as stream:
                json.dump(payload, stream)
            time.sleep(360)
            continue
        image = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
        image += chunk(b"tEXt", b"rushdino_test\0" + json.dumps(observed).encode() + b"\0" + b"x" * 80000)
        image += chunk(b"IDAT", zlib.compress(b"\0\xff\x80\0")) + chunk(b"IEND", b"")
        if mode != "no_image":
            item = {"type": "imageGeneration", "id": "fixture-image", "status": "completed", "result": base64.b64encode(image).decode()}
            if mode == "quota":
                item.update(status="failed", result="", failure={"type": "usageLimitExceeded", "limitId": "images", "resetsAt": 0})
            elif mode == "bad_image":
                item["result"] = "not-base64"
            elif mode == "truncated_png":
                item["result"] = base64.b64encode(image[:24]).decode()
            elif mode == "saved_path":
                item.update(result="", savedPath=private_path)
            send({"method": "item/completed", "params": {"threadId": "fixture-thread", "turnId": "fixture-turn", "item": item}})
        if mode == "early_image":
            send({"id": request_id, "result": {"turn": {"id": "fixture-turn"}}})
        if mode == "image_then_quota":
            send({"method": "turn/completed", "params": {"threadId": "fixture-thread", "turn": {"id": "fixture-turn", "status": "failed", "error": {"codexErrorInfo": "usageLimitExceeded"}}}})
            continue
        send({"method": "turn/completed", "params": {"threadId": "fixture-thread", "turn": {"id": "fixture-turn", "status": "completed"}}})
        continue
    elif method == "initialized":
        continue
    else:
        result = {}
    if request_id is not None:
        send({"id": request_id, "result": result})
