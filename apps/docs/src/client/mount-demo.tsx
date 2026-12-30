import { hydrateRoot } from "react-dom/client";
import { HomeDemo } from "../components/HomeDemo";

hydrateRoot(document.querySelector("#home-demo")!, <HomeDemo />);
