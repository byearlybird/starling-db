// The worker the databases run in: only there does a browser give out the file handles they're
// stored through. `serve` does the rest.
import { serve } from "@starlingdb/worker/serve";
import { databases } from "./db";

serve(databases);
