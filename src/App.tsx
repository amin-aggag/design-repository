import { createBrowserRouter } from "react-router";
import "./App.css";
import { Dashboard } from "./components/dashboard/Dashboard";
import { Toolbar } from "./components/toolbar/Toolbar";
import { EditPage } from "./components/edit/EditPage";
import { ErrorPage } from "./components/error/ErrorPage";

export const router = createBrowserRouter([
  {
    // Pathless root route: its ErrorBoundary is the app-wide fallback.
    // Errors from child routes bubble up here unless they define their own.
    ErrorBoundary: ErrorPage,
    children: [
      {
        index: true,
        element: (
          <>
            <Dashboard />
            <Toolbar />
          </>
        ),
      },
      {
        path: "edit/:designId",
        element: <EditPage />,
      },
      // Unmatched URLs bubble to the root boundary as a 404.
    ],
  },
]);
