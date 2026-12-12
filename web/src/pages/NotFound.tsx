import { Link } from "react-router";
import { Empty } from "@/components/ui/Misc";

export function NotFoundPage() {
  return (
    <Empty title="Page not found" action={<Link to="/" className="text-accent hover:underline">Go home</Link>}>
      This page doesn't exist.
    </Empty>
  );
}
