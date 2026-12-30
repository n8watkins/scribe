import { MemoryStore } from "../src/memory-store";
import { storeContract } from "./store-contract";

storeContract("in memory", async (entries, removed) => new MemoryStore(entries, new Set(removed)));
