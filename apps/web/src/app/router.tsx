import { createBrowserRouter, Link, Navigate, RouterProvider } from "react-router";
import { lazy, Suspense, useMemo, type ReactNode } from "react";
import { AppShell } from "./AppShell";
import { EmptyState, Loading, PageHeader } from "../design-system/components";

// Route-level code splitting (KI-014): each page is its own chunk.
const ProjectsPage = lazy(() => import("../features/projects/ProjectsPage").then((m) => ({ default: m.ProjectsPage })));
const ProjectDetailPage = lazy(() =>
  import("../features/projects/ProjectDetailPage").then((m) => ({ default: m.ProjectDetailPage })),
);
const FileDetailPage = lazy(() => import("../features/files/FileDetailPage").then((m) => ({ default: m.FileDetailPage })));
const QueryPage = lazy(() => import("../features/query/QueryPage").then((m) => ({ default: m.QueryPage })));
const CopilotPage = lazy(() => import("../features/copilot/CopilotPage").then((m) => ({ default: m.CopilotPage })));
const AnalyzePage = lazy(() => import("../features/analyze/AnalyzePage").then((m) => ({ default: m.AnalyzePage })));
const ReportsPage = lazy(() => import("../features/reports/ReportsPage").then((m) => ({ default: m.ReportsPage })));
const ReportEditorPage = lazy(() => import("../features/reports/ReportEditorPage").then((m) => ({ default: m.ReportEditorPage })));
const SharedReportPage = lazy(() => import("../features/reports/SharedReportPage").then((m) => ({ default: m.SharedReportPage })));
const SettingsPage = lazy(() => import("../features/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })));
const SearchPage = lazy(() => import("../features/search/SearchPage").then((m) => ({ default: m.SearchPage })));
const MembersPage = lazy(() => import("../features/members/MembersPage").then((m) => ({ default: m.MembersPage })));
const NewOrganisationPage = lazy(() =>
  import("../features/members/NewOrganisationPage").then((m) => ({ default: m.NewOrganisationPage })),
);
const TeamsPage = lazy(() => import("../features/teams/TeamsPage").then((m) => ({ default: m.TeamsPage })));
const AccessPage = lazy(() => import("../features/access/AccessPage").then((m) => ({ default: m.AccessPage })));
const PlatformPage = lazy(() => import("../features/platform/PlatformPage").then((m) => ({ default: m.PlatformPage })));
const AuditPage = lazy(() => import("../features/audit/AuditPage").then((m) => ({ default: m.AuditPage })));

function Page({ children }: { children: ReactNode }) {
  return <Suspense fallback={<Loading label="Loading page…" />}>{children}</Suspense>;
}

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
            { path: "projects", element: <Page><ProjectsPage /></Page> },
            { path: "projects/:projectId", element: <Page><ProjectDetailPage /></Page> },
            {
              path: "projects/:projectId/files/:fileId",
              element: (
                <Page>
                  <FileDetailPage />
                </Page>
              ),
            },
            { path: "projects/:projectId/query", element: <Page><QueryPage /></Page> },
            { path: "projects/:projectId/copilot", element: <Page><CopilotPage /></Page> },
            { path: "projects/:projectId/analyze", element: <Page><AnalyzePage /></Page> },
            { path: "projects/:projectId/reports", element: <Page><ReportsPage /></Page> },
            { path: "projects/:projectId/reports/:reportId", element: <Page><ReportEditorPage /></Page> },
            { path: "shared/reports/:token", element: <Page><SharedReportPage /></Page> },
            { path: "search", element: <Page><SearchPage /></Page> },
            { path: "settings", element: <Page><SettingsPage /></Page> },
            { path: "members", element: <Page><MembersPage /></Page> },
            { path: "organisations/new", element: <Page><NewOrganisationPage /></Page> },
            { path: "teams", element: <Page><TeamsPage /></Page> },
            { path: "access", element: <Page><AccessPage /></Page> },
            { path: "platform", element: <Page><PlatformPage /></Page> },
            { path: "audit", element: <Page><AuditPage /></Page> },
            { path: "*", element: <NotFound /> },
          ],
        },
      ]),
    [onSignOut],
  );
  return <RouterProvider router={router} />;
}
