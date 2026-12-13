import { Features } from "@/components/site/features";
import { Hero } from "@/components/site/hero";
import { Nav } from "@/components/site/nav";
import { Safety } from "@/components/site/safety";
import { PageEffects } from "@/components/site/effects";
import { Closing, Footer, Start } from "@/components/site/start";

export default function Home() {
  return (
    <>
      <a href="#top" className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[80] focus:rounded-md focus:bg-canvas focus:px-3 focus:py-2">
        Skip to content
      </a>
      <Nav />
      <main>
        <Hero />
        <Features />
        <Safety />
        <Start />
        <Closing />
      </main>
      <Footer />
      <PageEffects />
    </>
  );
}
