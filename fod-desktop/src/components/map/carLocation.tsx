import { useEffect, useRef } from "react";
import { useSelector } from "react-redux";
import { validateCarLocation } from "../../utils/MapUtils";
import mapboxgl from "mapbox-gl";
import "mapbox-gl/dist/mapbox-gl.css";
import { RootState } from "@/store";

const CarLocation = ({ map }) => {
  const carMarker = useRef<mapboxgl.Marker | null>(null);
  const labelRef = useRef<HTMLSpanElement | null>(null);
  const carLocation = useSelector((state: RootState) => state.SystemHealth.carData.data.primary_data);
  const { selectedQueue } = useSelector((state: RootState) => state.MapReducer);
  const showVehicle = useSelector(
    (state: RootState) => state.MapReducer?.mapVisibility?.showVehicle ?? true
  );
  const showLabels = useSelector(
    (state: RootState) => state.MapReducer?.mapVisibility?.showLabels ?? true
  );

  //update vehicle location
  useEffect(() => {
    const clearMarker = () => {
      if (carMarker.current) {
        carMarker.current.remove();
        carMarker.current = null;
      }
      labelRef.current = null;
    };

    if (!map?.current || !showVehicle) {
      clearMarker();
      return;
    }

    const validatedCarLocation = validateCarLocation(carLocation);
    if (!validatedCarLocation) {
      clearMarker();
      return;
    }

    if (!carMarker.current) {
      const carElement = document.createElement("div");
      carElement.className = "car-icon";

      const labelEl = document.createElement("span");
      labelEl.className = "map-marker-label";
      labelEl.textContent = "Vehicle";
      carElement.appendChild(labelEl);
      labelRef.current = labelEl;

      carMarker.current = new mapboxgl.Marker(carElement);
      carMarker.current.setRotationAlignment("map");
      carMarker.current.setLngLat(validatedCarLocation.coord);
      carMarker.current.addTo(map.current);
    } else {
      carMarker.current.setLngLat(validatedCarLocation.coord);
    }

    carMarker.current.setRotation(validatedCarLocation.heading);
    if (labelRef.current) {
      labelRef.current.style.display = showLabels ? "" : "none";
      labelRef.current.style.transform = `translateX(-50%) rotate(${-validatedCarLocation.heading}deg)`;
    }
  }, [carLocation, selectedQueue, map, showVehicle, showLabels]);

  useEffect(() => {
    return () => {
      if (carMarker.current) {
        carMarker.current.remove();
        carMarker.current = null;
      }
      labelRef.current = null;
    };
  }, []);

  return null;
};

export default CarLocation;
