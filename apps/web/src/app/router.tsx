import { createBrowserRouter, Link, Navigate, RouterProvider } from "react-router";
import { useMemo } from "react";
import { AuditPage } from "../features/audit/AuditPage";
import { ProjectDetailPage } from "../features/projects/ProjectDetailPage";
import { ProjectsPage } from "../features/projects/ProjectsPage";
import { AppShell } from "./AppShell";
import { EmptyState, PageHeader } from "../design-system/components";

function NotFound() {
  return (
    <div className="stack">
      <PageHeader title="Page not found" />
      <EmptyState>
        That page does not exist. <Link to="/projects">Go to projects</Link>
      </EmptyState>
    </div>
  );
}

export function AppRouter({ onSignOut }: { onSignOut?: () => void }) {
  const router = useMemo(
    () =>
      createBrowserRouter([
        {
          path: "/",
          element: <AppShell onSignOut={onSignOut} />,
          children: [
            { index: true, element: <Navigate to="/projects" replace /> },
            { path: "projects", element: <ProjectsPage /> },
            { path: "projects/:projectId", element: <ProjectDetailPage /> },
            { path: "audit", element: <AuditPage /> },
            { path: "*", element: <NotFound /> },
          ],
        },
      ]),
    [onSignOut],
  );
  return <RouterProvider router={router} />;
}
