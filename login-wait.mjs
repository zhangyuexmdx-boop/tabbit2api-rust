import { runLogin } from "./src/login.js";

runLogin({ refresh: true, waitForLogin: true, loginTimeoutMs: 180_000 })
  .then(() => console.log("LOGIN_OK"))
  .catch((error) => {
    console.error("LOGIN_FAILED:", error?.message || error);
    process.exitCode = 1;
  });
