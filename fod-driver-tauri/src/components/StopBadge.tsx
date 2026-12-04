import React from 'react';

const StopBadge: React.FC = () => {
  return (
    <div className="relative w-32 h-32 flex items-center justify-center">
      <div className="stop-sign w-32 h-32 text-white font-bold text-3xl flex items-center justify-center shadow-lg">
        STOP
      </div>
    </div>
  );
};

export default StopBadge;
