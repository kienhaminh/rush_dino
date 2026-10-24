import { createContext } from "react";

/** Sends a reply as the user. Absent while the chat cannot take a message. */
export const InlineUiSend = createContext<((message: string) => void) | null>(
  null,
);
