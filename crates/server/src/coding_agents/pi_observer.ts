const permissionTitle = "RushDino tool permission";
const permissionPrefix = "RUSHDINO_TOOL_PERMISSION:";
const readyCommand = "rushdino-permission-bridge-ready";
const supportedTools = new Set(["read", "bash", "edit", "write", "grep", "find", "ls"]);
const maxPayloadLength = 256_000;

export default function (pi: any) {
  pi.on("tool_call", async (event: any, ctx: any) => {
    const toolName = event?.toolName;
    if (typeof toolName !== "string" || !supportedTools.has(toolName)) {
      return { block: true, reason: "RushDino does not support this tool." };
    }

    let encoded: string;
    try {
      encoded = JSON.stringify({ toolName, input: event.input });
    } catch {
      return { block: true, reason: "RushDino could not validate this tool call." };
    }
    if (typeof encoded !== "string" || encoded.length > maxPayloadLength) {
      return { block: true, reason: "RushDino could not validate this oversized tool call." };
    }

    let confirmed = false;
    try {
      confirmed = await ctx.ui.confirm(permissionTitle, permissionPrefix + encoded);
    } catch {
      // RPC and permission failures must fail closed.
    }
    if (!confirmed) {
      return { block: true, reason: "RushDino denied this tool call." };
    }
    return undefined;
  });

  // The host checks get_commands for this command before it ever sends a prompt.
  pi.registerCommand(readyCommand, {
    description: "Internal RushDino permission bridge readiness check",
    handler: async () => undefined,
  });
}
