<!--
	Imports de relevé du dossier (les plus récents d'abord) : compte, période couverte, soldes, nombre de
	lignes importées, ignorées (doublons) et confirmées. Lecture seule ; chaque import ouvre ses lignes.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { ImportReleve } from '#lib/api/releves.ts';
	import type { CompteTresorerie } from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		imports: readonly ImportReleve[];
		comptes: readonly CompteTresorerie[];
		regional: Regional;
		choisi: Uuid | null;
	}

	let { cabinet, dossier, imports, comptes, regional, choisi }: Props = $props();

	const nomCompte = (id: string) => comptes.find((c) => c.id === id)?.nom ?? '—';
	const lien = (id: string) =>
		resolve(`releves/?cabinet=${cabinet}&dossier=${dossier}&import=${id}`);
	const periode = (i: ImportReleve) =>
		i.premiere_date !== null && i.derniere_date !== null
			? `${afficherDate(i.premiere_date, regional)} – ${afficherDate(i.derniere_date, regional)}`
			: '—';
</script>

<section aria-labelledby="titre-imports">
	<h2 id="titre-imports">Imports</h2>
	{#if imports.length === 0}
		<p>Aucun relevé importé pour l’instant.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Imports de relevés">
			<table class="table-edition">
				<caption>Imports de relevés ({regional.devise})</caption>
				<thead>
					<tr>
						<th scope="col">Import</th>
						<th scope="col">Compte</th>
						<th scope="col">Période</th>
						<th scope="col" class="num">Solde de début</th>
						<th scope="col" class="num">Solde de fin</th>
						<th scope="col" class="num">Lignes importées</th>
						<th scope="col" class="num">Ignorées</th>
						<th scope="col">Importé le</th>
					</tr>
				</thead>
				<tbody>
					{#each imports as i (i.id)}
						<tr aria-current={i.id === choisi ? 'true' : undefined}>
							<th scope="row">
								<a href={lien(i.id)} aria-label={`Lignes de l’import n° ${i.rang}`}>n° {i.rang}</a>
							</th>
							<td><bdi>{nomCompte(i.compte_tresorerie)}</bdi></td>
							<td>{periode(i)}</td>
							<td class="num">
								{i.solde_debut === null ? '—' : afficherMontant(i.solde_debut, regional)}
							</td>
							<td class="num">
								{i.solde_fin === null ? '—' : afficherMontant(i.solde_fin, regional)}
							</td>
							<td class="num">{i.lignes_importees}</td>
							<td class="num">{i.lignes_ignorees}</td>
							<td>{dateHeure(i.importe_le, regional)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</section>
