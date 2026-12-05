// The worker the database runs in: only there does a browser give out the file handles it's
// stored through. `serve` does the rest.
import { serve } from "@starlingdb/worker/serve";
import { databases } from "./db";

serve(databases);
