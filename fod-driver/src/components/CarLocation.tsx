import React, { useEffect, useRef } from 'react';
import mapboxgl, { type Map } from 'mapbox-gl';
import { createPortal } from 'react-dom';

interface CarLocationProps {
  location: {
    lat: number;
    lon: number;
    heading: number;
  };
  children: React.ReactNode;
  map: Map;
}

const CarLocation: React.FC<CarLocationProps> = ({ location, children, map }) => {
  const markerRef = useRef<mapboxgl.Marker | null>(null);
  const markerContainerRef = useRef<HTMLDivElement>(document.createElement('div'));
  const latestLocationRef = useRef(location);
  latestLocationRef.current = location;

  useEffect(() => {
    const container = markerContainerRef.current;
    const current = latestLocationRef.current;

    const marker = new mapboxgl.Marker(container)
      .setLngLat([current.lon, current.lat])
      .setRotation(current.heading)
      .setRotationAlignment('map')
      .addTo(map);
    markerRef.current = marker;

    return () => {
      marker.remove();
      markerRef.current = null;
    };
  }, [map]);

  useEffect(() => {
    markerRef.current?.setLngLat([location.lon, location.lat]).setRotation(location.heading);
    map.setCenter([location.lon, location.lat]);
    map.setBearing(location.heading);
  }, [map, location.lat, location.lon, location.heading]);

  return createPortal(
    <>
      <div className="car-line" />
      {children}
    </>,
    markerContainerRef.current
  );
};

export default CarLocation;
