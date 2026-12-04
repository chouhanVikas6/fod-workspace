import * as React from "react";
import { SVGProps } from "react";

const ArrowDown = (props: SVGProps<SVGSVGElement>) => (
  <svg
    xmlns="http://www.w3.org/2000/svg"
    xmlSpace="preserve"
    width={256}
    height={256}
    // viewBox="0 0 90 90" // Ensures responsiveness
    className={props.className} // Accepts className for styling
    {...props}
  >
    <g
      style={{
        stroke: "none",
        strokeWidth: 0,
        strokeDasharray: "none",
        strokeLinecap: "butt",
        strokeLinejoin: "miter",
        strokeMiterlimit: 10,
        fill: "none",
        fillRule: "nonzero",
        opacity: 1,
      }}
    >
      <path
        d="M46.969 89.104a2.611 2.611 0 0 1-3.937 0L13.299 54.989c-.932-1.072-.171-2.743 1.25-2.743h14.249V1.91A1.91 1.91 0 0 1 30.708 0h28.584a1.91 1.91 0 0 1 1.91 1.91v50.336h14.249c1.421 0 2.182 1.671 1.25 2.743L46.969 89.104z"
        style={{
          stroke: "none",
          strokeWidth: 1,
          strokeDasharray: "none",
          strokeLinecap: "butt",
          strokeLinejoin: "miter",
          strokeMiterlimit: 10,
          fill: "currentColor", // Uses currentColor to inherit from className
          fillRule: "nonzero",
          opacity: 1,
        }}
        transform="matrix(2.81 0 0 2.81 1.407 1.407)"
      />
    </g>
  </svg>
);

export default ArrowDown;
