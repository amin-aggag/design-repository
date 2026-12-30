import { isRouteErrorResponse, useRouteError } from "react-router";
import "./ErrorPage.css";

// App-wide fallback. Rendered by React Router whenever a route throws while
// rendering, or in a loader/action, or when no route matches (404).
// Routes can define their own ErrorBoundary to override this.
export function ErrorPage() {
  const error = useRouteError();

  let title = "Something went wrong";
  let message = "An unexpected error occurred.";

  if (isRouteErrorResponse(error)) {
    title = `${error.status} ${error.statusText}`;
    message = typeof error.data === "string" ? error.data : message;
  } else if (error instanceof Error) {
    message = error.message;
  }

  return (
    <div role="alert" className="error">
      <h1>{title}</h1>
      <p>{message}</p>
      <a href="/">Back to dashboard</a>
    </div>
  );
}
