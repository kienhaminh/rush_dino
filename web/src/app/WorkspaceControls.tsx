import { HeaderIconButton } from "./HeaderIconButton";
import { useState } from "react";
import { BackgroundWorkDialog } from "../features/background-work/BackgroundWorkDialog";

export function WorkspaceControls() {
  const [backgroundOpen, setBackgroundOpen] = useState(false);
  return (
    <>
      <HeaderIconButton
        label="Background work"
        icon="activity"
        onClick={() => setBackgroundOpen(true)}
      />
      {backgroundOpen && (
        <BackgroundWorkDialog onClose={() => setBackgroundOpen(false)} />
      )}
    </>
  );
}
