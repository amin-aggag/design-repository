import { PlusIcon } from "../../icons/PlusIcon";
import "./addDesignButton.css";

export function AddDesignButton() {
    return (
        <button type="button" className="add-design-btn-wrapper" aria-label="Add design">
    <span className="popout-blur">
        <span className="popout">
            <span className="add-video add-icon">Video</span>
            <span className="add-link add-icon">Link</span>
            <span className="add-image add-icon">Image</span>
        </span>
        <span className="add-design-btn">
            <PlusIcon />
        </span>
    </span>
</button>
    )
}