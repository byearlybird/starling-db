import { hydrateRoot } from "react-dom/client";
import { HomeDemo } from "../components/home-demo";

hydrateRoot(document.querySelector("#home-demo")!, <HomeDemo />);
