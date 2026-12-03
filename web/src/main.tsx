import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { adoptLaunchSession } from "./api/client";
import { App } from "./app/App";
import "./main.css";

adoptLaunchSession();

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
