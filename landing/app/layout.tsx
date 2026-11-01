import type { Metadata } from "next";
import { Bricolage_Grotesque, Inter, JetBrains_Mono } from "next/font/google";
import "./globals.css";
import { THEME_SCRIPT } from "@/components/site/theme-script";

const inter = Inter({ subsets: ["latin", "vietnamese"], variable: "--font-inter" });
const jetbrainsMono = JetBrains_Mono({ subsets: ["latin"], variable: "--font-jetbrains-mono" });
const bricolage = Bricolage_Grotesque({ subsets: ["latin", "vietnamese"], axes: ["opsz", "wdth"], variable: "--font-bricolage" });

export const metadata: Metadata = {
  title: "RushDino · Hand it off to your AI assistant",
  description:
    "Tell RushDino what needs doing. It splits the job into steps, puts a team of AI agents to work, remembers what matters to you and asks you when a choice is yours.",
  keywords: ["AI assistant", "AI agents", "workflows", "memory", "OpenAI", "Anthropic", "Ollama", "Claude Code", "macOS"],
  openGraph: {
    title: "RushDino · Hand it off to your AI assistant",
    description: "Tell it what needs doing. It splits the job up, puts its agents to work and asks you when a choice is yours.",
    type: "website",
  },
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="en" className={`${inter.variable} ${jetbrainsMono.variable} ${bricolage.variable}`} suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: THEME_SCRIPT }} />
      </head>
      <body className="antialiased">{children}</body>
    </html>
  );
}
