import React, { useEffect, useRef } from 'react';

interface SpeedoMeterProps {
  speed: number;
  minSpeed: number;
  maxSpeed: number;
  breakpoints: [number, number];
}

const SpeedoMeter: React.FC<SpeedoMeterProps> = ({
  speed,
  minSpeed,
  maxSpeed,
  breakpoints,
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const textRef = useRef<HTMLParagraphElement | null>(null);
  const rotationRef = useRef(0);
  const speedRef = useRef(speed);
  const totalRot = ((90 / 100) * 180 * Math.PI) / 180;

  useEffect(() => {
    speedRef.current = speed;
  }, [speed]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    let animationFrameId: number;

    const getDotColor = (currentSpeed: number) => {
      if (currentSpeed < breakpoints[0]) {
        return '#fde047';
      } else if (currentSpeed >= breakpoints[0] && currentSpeed <= breakpoints[1]) {
        return '#22c55e';
      } else {
        return '#dc2626';
      }
    };

    const calcPointsCirc = (cx: number, cy: number, rad: number, dashLength: number) => {
      const n = rad / dashLength;
      const alpha = (Math.PI * 2) / n;
      const points: { x: number; y: number }[] = [];
      for (let i = 0; i < n; i++) {
        const theta = alpha * i;
        points.push({
          x: Math.cos(theta) * rad + cx,
          y: Math.sin(theta) * rad + cy,
        });
      }
      return points;
    };

    const animate = () => {
      const currentSpeed = speedRef.current;
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      const center = { x: 175, y: 175 };

      const range = maxSpeed - minSpeed;
      const normalizedSpeed = Math.max(minSpeed, Math.min(currentSpeed, maxSpeed));
      const targetRotation = ((normalizedSpeed - minSpeed) / range) * totalRot;

      if (rotationRef.current < targetRotation) {
        rotationRef.current += (1 * Math.PI) / 180;
        if (rotationRef.current > targetRotation) rotationRef.current = targetRotation;
      } else if (rotationRef.current > targetRotation) {
        rotationRef.current -= (1 * Math.PI) / 180;
        if (rotationRef.current < targetRotation) rotationRef.current = targetRotation;
      }

      const speedColor = getDotColor(normalizedSpeed);

      // Main arc
      ctx.beginPath();
      ctx.strokeStyle = speedColor;
      ctx.lineWidth = 3;
      const radius = 174;
      ctx.arc(center.x, center.y, radius, Math.PI, Math.PI + rotationRef.current);
      ctx.stroke();

      const drawDot = (x: number, y: number, dotRadius: number, dotColor: string) => {
        ctx.beginPath();
        ctx.arc(x, y, dotRadius, 0, 2 * Math.PI, false);
        ctx.fillStyle = dotColor;
        ctx.fill();
      };

      const drawDottedLine = (
        x1: number,
        y1: number,
        x2: number,
        y2: number,
        initialDotRadius: number,
        dotCount: number
      ) => {
        const dx = x2 - x1;
        const dy = y2 - y1;
        const spaceX = dx / (dotCount - 1);
        const spaceY = dy / (dotCount - 1);
        let newX = x1;
        let newY = y1;
        let dotRadius = initialDotRadius;

        for (let i = 0; i < dotCount; i++) {
          dotRadius = dotRadius >= 0.75 ? dotRadius - i * (0.5 / 15) : dotRadius;
          const dotColor = getDotColor(normalizedSpeed);
          drawDot(newX, newY, dotRadius, dotColor);
          newX += spaceX;
          newY += spaceY;
        }
      };

      const firstDottedLineDots = calcPointsCirc(center.x, center.y, 165, 1);
      for (const dot of firstDottedLineDots) {
        drawDottedLine(dot.x, dot.y, 175, 175, 1.75, 30);
      }

      // Speedometer triangle
      ctx.save();
      ctx.beginPath();
      ctx.translate(175, 175);
      ctx.rotate(rotationRef.current);
      ctx.moveTo(-75, 0);
      ctx.lineTo(-65, -10);
      ctx.lineTo(-65, 10);
      ctx.closePath();
      ctx.fillStyle = speedColor;
      ctx.fill();
      ctx.restore();

      if (textRef.current) {
        textRef.current.innerHTML = `${currentSpeed}kmh`;
      }
      animationFrameId = requestAnimationFrame(animate);
    };

    animate();

    return () => {
      cancelAnimationFrame(animationFrameId);
    };
  }, [minSpeed, maxSpeed, breakpoints, totalRot]);

  return (
    <>
      <canvas
        ref={canvasRef}
        height="175"
        width="340"
        className="absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 bg-transparent m-auto"
      />
      <p ref={textRef} className="absolute text-6xl font-bold">
        0 kmh
      </p>
    </>
  );
};

export default SpeedoMeter;
