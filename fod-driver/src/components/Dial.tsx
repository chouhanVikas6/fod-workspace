import React, { useEffect, useMemo, useRef } from 'react';

interface DialProps {
  centerPoint?: number;
  min?: number;
  max?: number;
  step?: number;
  value?: number;
}

const Dial: React.FC<DialProps> = ({ min = -100, max = 100, value = 0 }) => {
  const range = useMemo(
    () => Array.from({ length: max - min + 1 }, (_, i) => i + min),
    [min, max]
  );
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const element = document.getElementById(`item-${value}`);
    if (element && containerRef.current) {
      element.scrollIntoView({ inline: 'center', behavior: 'smooth' });
    }
  }, [value]);

  return (
    <div
      ref={containerRef}
      className="relative w-[650px] h-[75px] overflow-x-scroll no-scrollbar"
    >
      <div className="flex space-x-1 px-12">
        {range.map((ele) => (
          <div
            key={ele}
            id={`item-${ele}`}
            className="min-w-[25px] w-[25px] h-full flex flex-col overflow-hidden"
          >
            <div className="text-center text-gray-500 text-lg font-semibold">|</div>
            <span className="text-black text-center text-sm">{ele}</span>
            <div className="text-center text-gray-500 text-lg font-semibold">|</div>
          </div>
        ))}
      </div>
    </div>
  );
};

export default Dial;
