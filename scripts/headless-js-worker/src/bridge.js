((send, requestText) => {
  "use strict";
  const parse = JSON.parse;
  const stringify = JSON.stringify;
  const freeze = Object.freeze;
  const keys = Object.keys;
  const encoderSize = text => {
    let bytes = 0;
    for (const c of text) {
      const code = c.codePointAt(0);
      bytes += code <= 0x7f ? 1 : code <= 0x7ff ? 2 : code <= 0xffff ? 3 : 4;
    }
    return bytes;
  };
  const promise = Promise;
  const then = Function.prototype.call.bind(Promise.prototype.then);
  for (const intrinsic of [Object, Array, String, Map, Promise, Function]) {
    freeze(intrinsic.prototype);
    freeze(intrinsic);
  }
  const request = parse(requestText);
  const pending = new Map();
  const get = pending.get.bind(pending);
  const set = pending.set.bind(pending);
  const remove = pending.delete.bind(pending);
  let outstanding = 0;
  let sequence = 0;
  let finished = false;
  let terminalSent = false;
  let emitted = 0;
  let failure = null;
  const deepFreeze = value => {
    if (value && typeof value === "object") {
      for (const key of keys(value)) deepFreeze(value[key]);
      freeze(value);
    }
    return value;
  };
  const write = value => send(stringify(value));
  const finish = () => {
    if (finished && outstanding === 0 && !terminalSent) {
      terminalSent = true;
      write({kind: "complete", failed: failure !== null, failure});
    }
  };
  const rd = freeze({
    call(commandId, arguments_) {
      if (terminalSent) throw new Error("execution_finished");
      const id = ++sequence;
      if (id > 64) {
        write({kind: "limit", reason: "admission_limit"});
        throw new Error("admission_limit");
      }
      if (typeof commandId !== "string" || commandId === "exec.script" || commandId === "exec.task") {
        write({kind: "denied", id, reason: "invalid_or_nested_command"});
        throw new Error("invalid_or_nested_command");
      }
      const text = stringify({kind: "call", id, commandId, arguments: arguments_});
      if (encoderSize(text) > 32 * 1024) {
        write({kind: "limit", reason: "argument_limit"});
        throw new Error("argument_limit");
      }
      let resolve;
      const result = new promise(r => { resolve = r; });
      set(id, resolve);
      outstanding++;
      send(text);
      return result;
    },
    emit(value) {
      const text = stringify({kind: "emit", value});
      const size = encoderSize(text);
      if (emitted + size > 32 * 1024) {
        write({kind: "limit", reason: "output_limit"});
        throw new Error("output_limit");
      }
      emitted += size;
      send(text);
    },
    context: deepFreeze(request.context || {})
  });
  const AsyncFunction = (async function() {}).constructor;
  const script = new AsyncFunction("input", "rd", '"use strict";\n' + request.source);
  then(script(deepFreeze(request.input), rd),
    () => { finished = true; },
    () => { failure = "script_exception"; finished = true; });
  return freeze({
    done: () => { finish(); return terminalSent; },
    deliver(text) {
      const response = parse(text);
      const resolve = get(response.id);
      if (!resolve) throw new Error("unknown_response");
      remove(response.id);
      outstanding--;
      resolve(deepFreeze(response.result));
    }
  });
})
