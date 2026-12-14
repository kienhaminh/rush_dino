import { Closing, Footer } from "@/components/site/closing";
import { PageEffects } from "@/components/site/effects";
import { Features } from "@/components/site/features";
import { Hero } from "@/components/site/hero";
import { How } from "@/components/site/how";
import { Nav } from "@/components/site/nav";
import { Why } from "@/components/site/why";

export default function Home() {
  return (
    <>
      <a href="#top" className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[80] focus:rounded-md focus:bg-canvas focus:px-3 focus:py-2">
        Skip to content
      </a>
      <Nav />
      <main>
        <Hero />
        <Why />
        <Features />
        <How />
        <Closing />
      </main>
      <Footer />
      <PageEffects />
    </>
  );
}
