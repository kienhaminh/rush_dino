"use client";

import { MotionConfig } from "motion/react";
import { Agents } from "./agents";
import { Backdrop } from "./backdrop";
import { GetStarted } from "./get-started";
import { Hero } from "./hero";
import { Learning } from "./learning";
import { Memory } from "./memory";
import { Messaging } from "./messaging";
import { Models } from "./models";
import { Narrator } from "./narrator";
import { Nav } from "./nav";
import { Pager } from "./pager";
import { Playbooks } from "./playbooks";
import { Safety } from "./safety";
import { useSlideObserver } from "./story-store";
import { Tokens } from "./tokens";
import { Workflows } from "./workflows";

export function Story() {
  useSlideObserver();
  return (
    <MotionConfig reducedMotion="user">
      <Nav />
      <Backdrop />
      <main className="relative z-10">
        <Hero />
        <Agents />
        <Workflows />
        <Playbooks />
        <Memory />
        <Learning />
        <Tokens />
        <Messaging />
        <Models />
        <Safety />
        <GetStarted />
      </main>
      <Pager />
      <Narrator />
    </MotionConfig>
  );
}
