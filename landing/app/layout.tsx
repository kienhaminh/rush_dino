import type { Metadata } from "next";
import { Be_Vietnam_Pro, JetBrains_Mono } from "next/font/google";
import "./globals.css";
import { THEME_SCRIPT } from "@/components/site/theme-script";

const vietnam = Be_Vietnam_Pro({
  subsets: ["latin", "vietnamese"],
  weight: ["400", "500", "600", "700"],
  variable: "--font-vietnam",
});
const jetbrainsMono = JetBrains_Mono({ subsets: ["latin"], variable: "--font-jetbrains-mono" });

const TITLE = "RushDino · Your coding agents, working as one team";
const DESCRIPTION =
  "RushDino turns Claude Code, Codex, OpenCode and Antigravity into teammates you talk to in one chat. It runs on your Mac or your own server.";

export const metadata: Metadata = {
  metadataBase: new URL("https://rushdino.app"),
  title: TITLE,
  description: DESCRIPTION,
  keywords: ["coding agents", "Claude Code", "Codex", "OpenCode", "Antigravity", "AI team", "macOS", "self-hosted"],
  alternates: { canonical: "https://rushdino.app" },
  openGraph: {
    title: TITLE,
    description: DESCRIPTION,
    url: "https://rushdino.app",
    siteName: "RushDino",
    locale: "en_US",
    type: "website",
  },
  twitter: {
    card: "summary_large_image",
    title: TITLE,
    description: DESCRIPTION,
  },
  robots: {
    index: true,
    follow: true,
  },
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="en" className={`${vietnam.variable} ${jetbrainsMono.variable}`} suppressHydrationWarning>
      <head>
        <meta name="color-scheme" content="light dark" />
        <script dangerouslySetInnerHTML={{ __html: THEME_SCRIPT }} />
      </head>
      <body className="antialiased">{children}</body>
    </html>
  );
}
