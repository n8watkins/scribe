import { connector } from "./app";
import { EXAMPLES, MemoryStore } from "./memory-store";

export { Gate } from "./gate";

// Not decided yet where the notes are kept, so these are invented ones.
export default connector(() => new MemoryStore(EXAMPLES));
