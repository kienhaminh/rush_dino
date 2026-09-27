((send, startText) => {
  "use strict";
  const parse = JSON.parse;
  const stringify = JSON.stringify;
  const freeze = Object.freeze;
  const keys = Object.keys;
  const isFrozen = Object.isFrozen;
  const byteLength = text => {
    let bytes = 0;
    for (const c of text) {
      const code = c.codePointAt(0);
      bytes += code <= 0x7f ? 1 : code <= 0x7ff ? 2 : code <= 0xffff ? 3 : 4;
    }
    return bytes;
  };
  const promise = Promise;
  const then = Function.prototype.call.bind(Promise.prototype.then);
  const ErrorType = Error;
  for (const intrinsic of [Object, Array, String, Map, Promise, Function, Error, JSON]) {
    if (intrinsic.prototype) freeze(intrinsic.prototype);
    freeze(intrinsic);
  }
  const start = parse(startText);
  const limits = start.limits;
  const pending = new Map();
  const get = pending.get.bind(pending);
  const set = pending.set.bind(pending);
  const remove = pending.delete.bind(pending);
  let sequence = 0;
  let output = 0;
  let limit = null;
  let settled = null;
  let completion = null;
  const deepFreeze = value => {
    if (value && typeof value === "object" && !isFrozen(value)) {
      for (const key of keys(value)) deepFreeze(value[key]);
      freeze(value);
    }
    return value;
  };
  const refuse = reason => {
    limit = limit || reason;
    return new ErrorType(reason + "_limit");
  };
  const rd = freeze({
    call(commandId, args, options) {
      if (completion) throw new ErrorType("execution_finished");
      if (typeof commandId !== "string") throw new TypeError("commandId must be a string");
      if (sequence >= limits.maxCalls) throw refuse("calls");
      const requestId = options && options.requestId;
      if (requestId !== undefined && typeof requestId !== "string") {
        throw new TypeError("requestId must be a string");
      }
      const id = ++sequence;
      const text = stringify({kind: "call", id, commandId, arguments: args === undefined ? {} : args,
        requestId: requestId === undefined ? null : requestId});
      if (byteLength(text) > 200 * 1024) throw refuse("arguments");
      let resolve;
      let reject;
      const result = new promise((ok, fail) => { resolve = ok; reject = fail; });
      set(id, {resolve, reject});
      send(text);
      return result;
    },
    emit(value) {
      if (completion) throw new ErrorType("execution_finished");
      const text = stringify({kind: "emit", value: value === undefined ? null : value});
      const size = byteLength(text);
      if (output + size > limits.outputBytes) throw refuse("output");
      output += size;
      send(text);
    },
    context: deepFreeze(start.context || {})
  });
  const errorOf = e => ({
    name: e && typeof e === "object" ? String(e.name) : "Error",
    message: String(e && typeof e === "object" ? e.message : e).slice(0, 2000)
  });
  const AsyncFunction = (async function() {}).constructor;
  try {
    const script = new AsyncFunction("input", "rd", '"use strict";\n' + start.source);
    then(script(deepFreeze(start.input === undefined ? null : start.input), rd),
      value => { settled = {ok: true, value}; },
      error => { settled = {ok: false, error}; });
  } catch (error) {
    settled = {ok: false, error};
  }
  const finish = () => {
    if (completion) return;
    if (!settled.ok) {
      const error = errorOf(settled.error);
      const memory = error.message === "out of memory";
      completion = limit || memory ? "limit" : "threw";
      send(stringify({kind: "complete", completion, reason: memory ? "memory" : limit, error}));
      return;
    }
    const text = stringify({kind: "complete", completion: "returned",
      value: settled.value === undefined ? null : settled.value});
    if (output + byteLength(text) > limits.outputBytes) {
      completion = "limit";
      send(stringify({kind: "complete", completion, reason: "output",
        error: {name: "Error", message: "the return value exceeds the output limit"}}));
      return;
    }
    completion = "returned";
    send(text);
  };
  return freeze({
    step(cpuSpent) {
      if (completion) return completion;
      if (cpuSpent) limit = "cpu";
      if (settled && pending.size === 0) finish();
      else if (!settled && pending.size === 0) {
        completion = "stalled";
        send(stringify({kind: "complete", completion,
          error: {name: "Error", message: "the script awaits a promise nothing can settle"}}));
      }
      return completion;
    },
    deliver(text) {
      const response = parse(text);
      const waiter = get(response.id);
      if (!waiter) throw new ErrorType("unknown_response");
      remove(response.id);
      if (response.kind === "result") waiter.resolve(deepFreeze(response.result));
      else waiter.reject(new ErrorType(String(response.reason)));
    }
  });
})
