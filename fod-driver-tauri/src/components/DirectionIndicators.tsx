import React from 'react';

interface DirectionIndicatorsProps {
  direction: 'left' | 'right' | string;
}

const DirectionIndicators: React.FC<DirectionIndicatorsProps> = ({ direction }) => {
  if (direction === 'left') {
    return (
      <div className="flex justify-around items-center w-full">
        <video autoPlay loop muted playsInline>
          <source src="./assets/left-indicator.webm" type="video/webm" />
          Your browser does not support the video tag.
        </video>
      </div>
    );
  }

  return (
    <div className="flex justify-around items-center w-full">
      <video autoPlay loop muted playsInline>
        <source src="./assets/right-indicator.webm" type="video/webm" />
        Your browser does not support the video tag.
      </video>
    </div>
  );
};

export default DirectionIndicators;
