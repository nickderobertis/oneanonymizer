// The identity of the run whose scan the test records: one `just check` shares it across
// its Nx invocations, and any other invocation gets one of its own, so a recorded wall
// clock is replayed only inside the check that measured it.
import { randomUUID } from "node:crypto";

console.log(process.env.ONEANONYMIZER_CHECK_RUN || randomUUID());
