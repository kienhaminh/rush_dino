import { z } from "zod/v4";

// Use Zod's interpreter without probing dynamic code in the offline renderer.
z.config({ jitless: true });
